//! The Fades application. `main.rs` starts it with [`run`]; an edition that carries an
//! add-on starts it the same way, with the add-on ([`addon`]).

mod activity;
pub mod addon;
#[cfg(test)]
mod alloc_count;
mod analysis_queue;
mod app;
mod arrangement;
mod audio_bench;
mod audio_health;
mod audio_rest;
mod audio_trouble;
mod audio_watch;
mod auto_cue;
mod auto_gain;
mod automatic_cues;
mod automation;
mod background_jobs;
mod background_pace;
mod beat_grid_queue;
mod beat_model;
mod bounded;
mod bridge_box;
mod browser;
#[cfg(test)]
mod build_date;
#[cfg(any(target_os = "ios", test))]
mod camera_scan;
mod clip_meter;
mod clipboard;
mod collections;
mod columns;
mod command_backlog;
#[cfg(test)]
mod contrast_audit;
mod controls;
#[cfg(target_os = "ios")]
mod coreml_probe;
mod cover_colour;
mod covers;
mod cue_list;
mod cue_look;
mod deck_informer;
mod deck_pad_mode;
mod deck_tint;
mod deck_view;
mod deck_watch;
mod density;
mod device_scan;
mod device_test;
mod dialog;
mod dirs;
mod dn2;
mod drive_watch;
mod escape;
mod favorites;
mod features;
mod folder_choices;
mod frame_gap;
mod fx_menu;
mod fx_view;
mod gpu;
mod grid_edit;
mod grid_fix;
mod guest_analysis;
mod guests;
mod hub;
mod i18n;
mod icon;
mod idle_sleep;
mod inputs_wanted;
#[cfg(target_os = "ios")]
mod ios_audio;
#[cfg(target_os = "ios")]
mod ios_window;
mod jog;
mod keep_awake;
mod key_shift;
mod key_view;
mod keys;
mod kits;
mod launchpad;
mod layout_plan;
mod layouts;
mod learn_mode;
mod live_input;
mod live_key;
mod load_resets;
mod matching;
mod measure_queue;
mod measure_stream;
mod memory;
#[cfg(target_os = "macos")]
mod menu;
mod menu_columns;
mod meters;
mod midi_clock;
mod midi_clock_gate;
mod mixer_cards;
mod mixer_layout;
mod mixer_menu;
mod mixer_view;
mod modal;
mod model_bundle;
mod moves;
#[cfg(target_os = "macos")]
mod music_api;
mod music_folders;
mod native_dialog;
mod next_cue;
mod outbox_origin;
mod pad_move;
mod palette_editor;
mod phone;
mod platter;
mod played;
mod played_lately;
mod power_source;
mod prefs;
mod preview;
#[cfg(target_os = "macos")]
mod quit_event;
mod realtime_stems;
mod received;
mod recorder;
mod repaint;
mod repeat;
mod rescan_queue;
mod retag;
#[cfg(any(target_os = "ios", test))]
mod route_watch;
mod sample_capture;
mod sample_view;
mod screen;
mod scroll_clock;
mod search_combo;
mod section_cues;
mod select;
mod selection;
mod session_files;
mod set_feeder;
mod set_file;
mod set_folder;
mod set_play;
mod set_stems;
mod set_takes;
mod setup;
mod single_instance;
mod slip_roll;
mod smartlist_editor;
mod snapshot;
mod snapshots;
mod sound_model;
pub mod spikes;
mod star_rating;
mod status;
mod status_bar;
mod stem_jobs;
mod stems;
mod stop_signal;
mod storage;
mod streaming;
mod suggest_panel;
mod support;
mod sync_host;
mod tag_writer;
mod tap_tempo;
mod tempo_bend;
mod tempo_jumps;
mod theme;
mod timecode;
mod toast;
mod toolkit;
/// The app's one text style (`Ink`), for add-ons that draw with the same theme.
pub use toolkit::ink;
#[cfg(test)]
mod test_pictures;
mod track_edit;
mod track_editor;
mod track_end;
mod track_list;
mod track_sections;
mod track_store;
mod transfer_list;
mod transfer_view;
mod trash;
mod two_fingers;
#[cfg(test)]
mod ui_scan;
mod undo;
#[cfg(not(target_os = "ios"))]
mod usb_export;
mod watchdog;
mod waveform;
mod wheel;
mod widgets;
mod wifi_sync;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use eframe::egui::{self, CentralPanel, Panel, Ui};
use fades_engine::journal::Origin;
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
pub use drive_watch::{DriveKind, kind_of as drive_kind};
pub use retag::secrets;

pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "aac", "mp4", "flac", "wav", "aif", "aiff", "ogg",
];

/// Runs the app until its window closes, with `addons` plugged in (none in the plain build).
pub fn run(addons: Vec<Box<dyn addon::Addon>>) -> eframe::Result {
    start(addons, None)
}

/// [`run`] for a program that opens the add-ons in the add-ons folder, with `opener`.
pub fn run_opening(opener: addon::files::Opener) -> eframe::Result {
    start(Vec::new(), Some(opener))
}

/// The window the app opens in.
fn viewport() -> egui::ViewportBuilder {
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
    if let Some(icon) = icon::window_icon() {
        viewport = viewport.with_icon(icon);
    }
    viewport
}

fn start(
    addons: Vec<Box<dyn addon::Addon>>,
    opener: Option<addon::files::Opener>,
) -> eframe::Result {
    // `Fades --device-test`: the device test in a terminal, no window.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--device-test") {
        std::process::exit(device_test::cli::run(&args[1..]));
    }
    #[cfg(not(target_os = "ios"))]
    addon::register_builtin(Box::new(usb_export::UsbExport::of(browser::library_path())));
    addon::register(addons);
    // The folders picked in earlier runs, readable again.
    native_dialog::restore_access();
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
    // The embedded Overbridge helper's notes go to the log too.
    #[cfg(target_os = "macos")]
    support::tool_stderr::capture();
    // Before any worker thread lists the MIDI ports.
    fades_control::midi::start_on_main_thread();
    // After the log opens, so its lines are kept; before the engine starts.
    #[cfg(target_os = "ios")]
    ios_audio::prepare();
    // The switches of a memory measurement, then the footprint in the log.
    #[cfg(target_os = "ios")]
    {
        memory::read_flags();
        memory::start_log();
    }
    // Only when `Documents/coreml-probe.txt` exists: a memory diagnostic.
    #[cfg(target_os = "ios")]
    coreml_probe::start();
    #[cfg(target_os = "ios")]
    coreml_probe::request_stems();
    support::crash::install();
    let crash = support::crash::take_pending(&previous);
    let options = eframe::NativeOptions {
        viewport: viewport(),
        persistence_path: Some(prefs::ui_state_path()),
        wgpu_options: gpu::configuration(),
        ..Default::default()
    };
    let result = support::crash::tell_fatal(|| {
        eframe::run_native(
            "Fades",
            options,
            Box::new(move |cc| {
                let mut app = App::new();
                if let Some(opener) = opener {
                    app.open_addon_files(opener);
                }
                app.start_addons();
                app.start_update_check();
                app.stop = stop_signal::StopSignal::listen(cc.egui_ctx.clone());
                app.wakes = lock.map(|lock| lock.watch(cc.egui_ctx.clone()));
                if let Some(pending) = crash {
                    app.offer_crash_report(pending);
                }
                cc.egui_ctx.set_fonts(theme::fonts());
                theme::apply(&cc.egui_ctx);
                cc.egui_ctx.set_zoom_factor(theme::TOUCH_ZOOM);
                if cfg!(target_os = "ios") {
                    // A finger slides a little while it taps: that is still a tap.
                    cc.egui_ctx
                        .options_mut(|o| o.input_options.max_click_dist = 16.0);
                }
                theme::set_tooltips(&cc.egui_ctx, app.settings.show_tooltips);
                #[cfg(target_os = "macos")]
                match menu::AppMenu::install(&cc.egui_ctx, Arc::clone(&app.quit_asks)) {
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
    /// Where the beat model is (`beat_model::usable`; a test gives its own).
    beat_model: fn() -> Option<std::path::PathBuf>,
    beat_taps: [tap_tempo::BeatTapIn; DECKS],
    epoch: Instant,
    /// Where the phone hub's clock and battery come from (fixed in the tests).
    status_source: status_bar::Source,
    outbox: Vec<Command>,
    /// Which of the outbox's commands came from a gesture (`outbox_origin`).
    gestures: outbox_origin::Gestures,
    /// Commands the engine's queue had no room for, with who sent them,
    /// sent first at the next flush (`command_backlog`), and the log of
    /// the burst of refusals.
    backlog: Vec<(Origin, Command)>,
    queue_burst: command_backlog::Burst,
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
    /// The load and the dropouts as the status bar shows them.
    audio_health: audio_health::AudioHealth,
    /// The Diagnose recorder (`spikes`): follows its switch and the engine.
    spikes: spikes::Recorder,
    bend_base: [Option<f64>; DECKS],
    /// The custom waveform palette's window.
    palette_editor: palette_editor::PaletteEditor,
    automation: app::Automation,
    housekeeping: app::Housekeeping,
    external_sent: Option<bool>,
    key_reset_held: [Option<Instant>; DECKS],
    bend_held: [Option<(f64, Instant, f64)>; DECKS],
    slip_rolls: [slip_roll::SlipRoll; DECKS],
    next_screen: Instant,
    jog: [Jog; DECKS],
    /// Two fingers on a big waveform.
    fingers: two_fingers::Fingers,
    platters: [platter::Platter; DECKS],
    link: fades_link::Link,
    link_tempo: f64,
    /// The engine's last start after silence Link has seen.
    link_start: u32,
    link_peers: usize,
    link_join: app::LinkJoin,
    pad_pages: [app::PadPages; DECKS],
    pad_fx: [app::PadFxDeck; DECKS],
    loop_capture: Option<app::LoopCopyFor>,
    loop_saves: app::LoopSaves,
    motor_decks: [bool; DECKS],
    playing: [bool; DECKS],
    /// When sound was last heard playing (`background_pace::paced`).
    last_sound: Option<Instant>,
    /// Grids waiting for the deck that plays their track to stop.
    held_grids: Vec<browser::AnalysedGrid>,
    watch: [Option<track_store::Watch>; DECKS],
    decks_bottom: f32,
    /// The compact hub's open panel (`hub`).
    hub_slide: Option<hub::Slide>,
    /// The screen the library was opened from (`None`: the mixer or the main
    /// screen): the Library button goes back to it.
    hub_before_library: Option<hub::Slide>,
    /// How the hub drew last frame (`phone::on`).
    hub_form: app::HubForm,
    /// The screen an FX control of the hardware came from, and when the FX
    /// page it showed goes back to it.
    fx_back: Option<(Option<hub::Slide>, std::time::Instant)>,
    /// The controller's deck layers last seen: the phone follows a change.
    layers_seen: Option<[usize; 2]>,
    /// How much of the deck screen's height the deck spilled over the
    /// screen's foot (its touch-sized parts are taller than their plan):
    /// the waveform gives it back.
    hub_trim: f32,
    /// A phone's main screen: a pair, or all the decks without waves or
    /// stem controls (its A/B/C/D button). Kept for the session only: an
    /// iPad's saved `main_four` neither starts nor stops it.
    phone_shows: app::PhoneShows,
    /// The side a phone's column shows: its pages or its tools (the switch
    /// at its foot). Kept for the session; it stays as it was left.
    phone_column: app::PhoneColumn,
    /// What the main screen's decks and waves overflowed (or left over) the
    /// last frame, taken off (or given to) the waves.
    main_trim: f32,
    /// The FX row open over the mixer on the hub's main screen, and how tall
    /// it was drawn (the mixer takes the rest); none when it is closed.
    hub_fx_row: Option<f32>,
    /// The FX strip on the main screen: open, and as tall as it needed last frame.
    main_fx: Option<f32>,
    /// Where the hub's preferences icon was drawn last frame.
    hub_gear: egui::Rect,
    /// Where the hub's column of buttons starts, as this frame drew it.
    hub_column_left: Option<f32>,
    /// Where the hub's back button was drawn last frame.
    hub_back: egui::Rect,
    /// A touch that began at the screen's left edge: where, and where it is now.
    hub_swipe: Option<(egui::Pos2, egui::Pos2)>,
    /// Where the decks' block started last frame (under the FX row).
    decks_top: f32,
    /// The height the decks' block may take and leave the browser its
    /// least, this frame.
    decks_room: f32,
    /// A row's strips' edge while the User drags it (`strip_size`).
    strip_drag: Option<app::StripDrag>,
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
    focus: fades_control::focus::Focus,
    browse_mode: app::BrowseMode,
    /// When a browser control (the encoder) was last used, and the last
    /// value each FX control sent: what shows the FX page and what does not.
    fx_page_guard: app::FxPageGuard,
    history: History,
    undo: app::Undo,
    last_frame: Instant,
    status_synced: Instant,
    audio_missing: bool,
    /// Reads, reopens and restarts the audio device off the UI thread.
    audio_device: audio_watch::AudioDevice,
    #[cfg(target_os = "ios")]
    route_watch: route_watch::RouteWatch,
    recorder: recorder::Recorder,
    /// The tracks in the master out of the recording that runs.
    recorded_tracks: app::RecordedTracks,
    midi_clock: midi_clock::MidiClock,
    persist: bool,
    /// The move of the files into the music folder.
    moving: app::storage_move::Moving,
    music_folder: app::storage_move::MusicFolder,
    snapshot: Option<snapshot::Snapshot>,
    stop: stop_signal::StopSignal,
    /// Files handed over by later starts of Fades (none in tests).
    wakes: Option<single_instance::Wakes>,
    quit: app::Quit,
    quit_ask: Option<modal::Ask<()>>,
    /// Whether quitting would ask now, for the Mac's quit request
    /// (`quit_event`), read on the main thread outside the frame.
    quit_asks: Arc<AtomicBool>,
    reset_ask: Option<modal::Ask<()>>,
    /// The question before a snapshot replaces an Overbridge box's
    /// project.
    box_snapshot_ask: Option<modal::Ask<app::box_snapshots::LoadAsk>>,
    /// The question REC asks, and whether it is about stopping.
    rec_ask: Option<(modal::Ask<()>, bool)>,
    /// Set recording: SET, its part file, the question about one a crash
    /// left.
    set: app::SetState,
    audio_offer: app::AudioOffer,
    #[cfg(not(target_os = "ios"))]
    bridge_offer: app::BridgeOffer,
    /// A touch library load onto a playing deck, waiting for a yes.
    load_over: Option<app::LoadOver>,
    /// The device test, its result and the limits it gives.
    device_test: app::DeviceTestState,
    crash: Option<support::crash::Pending>,
    crash_ask: Option<modal::Ask<app::CrashAnswer>>,
    update: support::update::Check,
    update_install: app::UpdateInstall,
    /// The add-ons in files of their own, when this program opens them.
    addon_files: app::AddonFiles,
    /// The About box.
    about: app::About,
    dialog: dialog::Then<App>,
    gallery: Option<toolkit::Gallery>,
    full_screen: app::FullScreen,
    /// The master section's width in the app's bar at the last frame, to
    /// centre it.
    master_row_width: f32,
    /// Follows the main output's key for the readout in the app's bar.
    live_key: live_key::Follower,
    /// The timecode decks at run time.
    timecode: timecode::Runtime,
    /// The DN2 decks at run time.
    dn2: dn2::Runtime,
    /// A Launchpad driving the Wishes box on an Overbridge deck.
    launchpads: launchpad::Launchpads,
    /// The Digitone II deck's editor.
    #[cfg(any(target_os = "macos", windows))]
    dn2_editor: dn2::editor::Editor,
    /// How wide the app's bar's groups were at the last frame (the right
    /// side: to know whether the live key readout fits), to know whether
    /// the bar takes one row or two.
    bar_widths: app::bar_rows::Widths,
    /// The app's bar's rows this frame.
    bar_rows: usize,
    /// Learn mode's overlay: the mapping panel open.
    learn_view: learn_mode::overlay::View,
    /// Holds the screen on while a deck plays.
    keep_awake: keep_awake::KeepAwake,
    /// Idle sleep on battery (`idle_sleep`).
    idle: app::Idle,
    /// Wi-Fi sync: the library to the iPad (this computer) or from a computer
    /// (this device), shared with Preferences.
    wifi: wifi_sync::Handle,
    /// Fades Sync between this person's own devices, shared with Preferences.
    sync: sync_host::Handle,
    /// Where decks' raw files go and whether streaming is forced
    /// (`streaming`); `None`: decks never stream (the tests that do not
    /// ask for it).
    streaming: Option<streaming::Setup>,
    /// The files dropped on decks, until the app closes.
    session_files: session_files::SessionFiles,
    /// The setup, over the whole window while it is open.
    setup: setup::Setup,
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
        let mut browser = Browser::open(settings.collections.folders());
        browser.find_programs();
        browser.open_matching();
        // Before the import, which finds deleted tracks again.
        let deleted_to = trash::Trash::of_this_device();
        let memory = || trash::Memory::new(dirs::data().join(trash::MEMORY_FOLDER));
        browser.set_memory(deleted_to.own().is_none().then(memory));
        browser.set_trash(deleted_to);
        // Not while files are half moved: after that.
        let import_waits = settings.import_folders_at_startup
            && app::storage_move::goes_on(&settings.storage_move);
        if settings.import_folders_at_startup && !import_waits {
            browser.import_music_folders();
        }
        // Guests' stems of an earlier run go; this run's go at quit.
        let guest_stems = dirs::data().join(guests::stems::FOLDER);
        guests::stems::remove(&guest_stems);
        browser.set_guest_stems(Some(guest_stems));
        browser.set_snapshot_store(snapshots::Store::of_app());
        let mut app = Self::build(settings, engine, kits, browser, true);
        app.streaming = Some(streaming::start());
        app.session_files = session_files::SessionFiles::start(session_files::root());
        app.audio_missing = audio_missing;
        app.gallery = toolkit::Gallery::from_env();
        app.setup = setup::Setup::at_launch(first_run);
        app.music_folder.import_waits = import_waits;
        app.resume_move();
        app.launchpads.load_prefs(&app.settings.launchpad);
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
        app.bridge_offer = app::BridgeOffer::detached();
        // A DN2 on the test machine is never touched.
        app.dn2 = dn2::Runtime::detached(false);
        app.launchpads = launchpad::Launchpads::detached();
        // Nor does its editor: it draws a saved kit.
        #[cfg(any(target_os = "macos", windows))]
        {
            app.dn2_editor = dn2::editor::Editor::new(dn2::editor::offline);
        }
        app.status_source = status_bar::fixed;
        // The tests that switch Link on never reach the network.
        app.link = fades_link::Link::with_options(
            fades_engine::DEFAULT_CLOCK_BPM,
            fades_link::net::Options {
                interfaces: fades_link::net::Interfaces::Nowhere,
                ..Default::default()
            },
        );
        // A test machine on battery must not put the wiring tests to sleep.
        app.idle.power = power_source::mains;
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
            gestures: outbox_origin::Gestures::default(),
            backlog: Vec::new(),
            queue_burst: command_backlog::Burst::default(),
            deck_watch: deck_watch::DeckWatch::default(),
            set_import: None,
            mixer,
            clock_bpm: fades_engine::DEFAULT_CLOCK_BPM,
            tap: tap_tempo::TapTempo::default(),
            beat_model: beat_model::usable,
            beat_taps: std::array::from_fn(|_| tap_tempo::BeatTapIn::default()),
            epoch: Instant::now(),
            status_source: status_bar::system,
            browser: {
                browser.columns.clone_from(&settings.browser_columns);
                browser.set_left_width(settings.browser_left_width);
                browser.set_sources_hidden(settings.browser_sources_hidden);
                browser.favorites.clone_from(&settings.favorites);
                browser.panes.favorites = settings.show_favorites;
                browser.set_hidden_nodes(&settings.hidden_nodes());
                browser.set_tree_order(&settings.tree_order);
                browser.features.clone_from(&settings.features);
                browser.panes.preview_player = settings.show_preview_player;
                browser.row_height = settings.row_height;
                browser.lately.window = settings.played_window;
                browser.inplace_edit = settings.list_inplace_edit;
                browser.set_collections(settings.collections.clone());
                browser.set_sync_devices(
                    &settings
                        .fades_sync
                        .devices
                        .iter()
                        .map(|d| d.id.as_str())
                        .collect::<Vec<_>>(),
                );
                browser.set_folder_scans(settings.folder_scans.clone());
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
            palette_editor: palette_editor::PaletteEditor::default(),
            bend_held: [None; DECKS],
            slip_rolls: [slip_roll::SlipRoll::default(); DECKS],
            key_reset_held: [None; DECKS],
            external_sent: None,
            automation: app::Automation::default(),
            housekeeping: app::Housekeeping::default(),
            next_screen: Instant::now(),
            jog: [Jog::new(settings.jog_turntable); DECKS],
            fingers: two_fingers::Fingers::default(),
            platters: [platter::Platter::default(); DECKS],
            link: fades_link::Link::new(fades_engine::DEFAULT_CLOCK_BPM),
            link_tempo: 0.0,
            link_start: 0,
            link_peers: 0,
            link_join: app::LinkJoin::Shared,
            pad_pages: [app::PadPages::default(); DECKS],
            pad_fx: Default::default(),
            loop_capture: None,
            loop_saves: app::LoopSaves::default(),
            motor_decks: [false; DECKS],
            playing: [false; DECKS],
            last_sound: None,
            held_grids: Vec::new(),
            watch: std::array::from_fn(|_| None),
            decks_bottom: 0.0,
            hub_slide: None,
            hub_before_library: None,
            hub_form: app::HubForm::Desktop,
            fx_back: None,
            layers_seen: None,
            hub_trim: 0.0,
            phone_shows: app::PhoneShows::Pair,
            phone_column: app::PhoneColumn::Pages,
            main_trim: 0.0,
            hub_fx_row: None,
            main_fx: None,
            hub_gear: egui::Rect::NOTHING,
            hub_column_left: None,
            hub_back: egui::Rect::NOTHING,
            hub_swipe: None,
            decks_top: 0.0,
            decks_room: f32::INFINITY,
            strip_drag: None,
            browser_top: 0.0,
            drawn_rows: Vec::new(),
            sync_width: 0.0,
            play_clock: played::PlayClock::default(),
            browser_maximized: false,
            sizes_before_browser: None,
            focus: fades_control::focus::Focus::default(),
            browse_mode: app::BrowseMode::List,
            fx_page_guard: app::FxPageGuard::default(),
            history: History::default(),
            undo: app::Undo::default(),
            last_frame: Instant::now(),
            status_synced: Instant::now(),
            audio_missing: false,
            audio_device: audio_watch::AudioDevice::default(),
            idle: app::Idle::new(power_source::on_battery),
            #[cfg(target_os = "ios")]
            route_watch: route_watch::RouteWatch::new(),
            #[cfg(target_os = "macos")]
            menu: None,
            last_saved: Some(settings.clone()),
            recorded_tracks: app::RecordedTracks::default(),
            recorder: {
                let r = recorder::Recorder::default();
                r.set_gain(settings.recording_gain);
                r
            },
            midi_clock: midi_clock::MidiClock::default(),
            settings,
            prefs: Prefs::new(),
            watchdog: watchdog::Watch::new(persist),
            audio_health: audio_health::AudioHealth::default(),
            spikes: spikes::Recorder::new(persist),
            persist,
            snapshot: snapshot::Snapshot::from_env(),
            stop: stop_signal::StopSignal::default(),
            wakes: None,
            quit: app::Quit::Free,
            quit_ask: None,
            quit_asks: Arc::default(),
            reset_ask: None,
            box_snapshot_ask: None,
            rec_ask: None,
            set: app::SetState::default(),
            audio_offer: app::AudioOffer::default(),
            #[cfg(not(target_os = "ios"))]
            bridge_offer: app::BridgeOffer::default(),
            load_over: None,
            device_test: app::DeviceTestState::new(persist),
            crash: None,
            crash_ask: None,
            update: support::update::Check::none(),
            update_install: app::UpdateInstall::default(),
            addon_files: app::AddonFiles::default(),
            about: app::About::default(),
            gallery: None,
            streaming: None,
            session_files: session_files::SessionFiles::default(),
            setup: setup::Setup::default(),
            moving: app::storage_move::Moving::default(),
            music_folder: app::storage_move::MusicFolder::default(),
            full_screen: app::FullScreen::default(),
            master_row_width: 0.0,
            live_key: live_key::Follower::default(),
            timecode: timecode::Runtime::new(),
            dn2: dn2::Runtime::default(),
            launchpads: launchpad::Launchpads::default(),
            #[cfg(any(target_os = "macos", windows))]
            dn2_editor: dn2::editor::Editor::default(),
            bar_widths: app::bar_rows::Widths::default(),
            bar_rows: 1,
            learn_view: learn_mode::overlay::View::default(),
            dialog: dialog::Then::new("app"),
            // Tests never hold the screen of the machine they run on.
            keep_awake: if persist {
                keep_awake::KeepAwake::system()
            } else {
                keep_awake::KeepAwake::none()
            },
            // Tests never reach the machine's own library or network.
            wifi: std::rc::Rc::new(std::cell::RefCell::new(wifi_sync::WifiSync::new(
                if persist {
                    wifi_sync::Config::system()
                } else {
                    wifi_sync::Config::offline()
                },
            ))),
            sync: std::rc::Rc::new(std::cell::RefCell::new(sync_host::SyncHost::new(
                if persist {
                    sync_host::Config::system()
                } else {
                    sync_host::Config::offline()
                },
            ))),
        };
        app.prefs.wifi = Some(std::rc::Rc::clone(&app.wifi));
        app.prefs.sync = Some(std::rc::Rc::clone(&app.sync));
        for (deck, &range) in app.decks.iter_mut().zip(&app.settings.deck_tempo_ranges) {
            deck.set_tempo_range(range);
        }
        app.restore_deck_layouts();
        for (pages, &page) in app.pad_pages.iter_mut().zip(&app.settings.beat_jump_pages) {
            pages.beat_jump = page.clamp(1, 9);
        }
        for (deck, &mode) in app.decks.iter_mut().zip(&app.settings.pad_modes) {
            deck.pad_mode = crate::deck_pad_mode::DeckPadMode::starting(mode);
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
        let origins = self.gestures.take(self.outbox.len());
        if self.engine.is_err() {
            self.outbox.clear();
            self.backlog.clear();
            return;
        }
        // What an exact DVS deck's record does not allow goes no further.
        let exact = self.exact_decks();
        let (origins, commands): (Vec<_>, Vec<_>) = origins
            .into_iter()
            .zip(self.outbox.drain(..))
            .filter(|(_, c)| !timecode::exact::refuses(exact, c))
            // An Overbridge deck's SYNC stays on.
            .filter(|(_, c)| !dn2::master::refuses(self.dn2.decks, c))
            .map(|(o, c)| (o, dn2::translate(c, self.dn2.decks, &mut self.dn2.playing)))
            .unzip();
        self.deck_watch.note(&commands, Instant::now());
        let mut pending = std::mem::take(&mut self.backlog);
        pending.extend(origins.into_iter().zip(commands));
        // While a set plays, what it holds is the set's.
        if let Some(mask) = self.set_takeover() {
            pending.retain(|(origin, c)| set_play::passes_during_playback(*origin, c, &mask));
        }
        // A load a set recording sees says which track it is.
        let notes: Vec<u64> = if self.set_recording() || self.set_playing() {
            let decks: Vec<_> = pending.iter().map(|(_, c)| app::load_deck(c)).collect();
            decks
                .into_iter()
                .map(|d| d.map_or(0, |d| self.set_note_for_load(d)))
                .collect()
        } else {
            Vec::new()
        };
        let Ok(engine) = &mut self.engine else {
            return;
        };
        let mut pending = pending.into_iter();
        let mut notes = notes.into_iter();
        let mut stuck = Vec::new();
        for (origin, command) in pending.by_ref() {
            let note = notes.next().unwrap_or(0);
            if let Err(command) = engine.controller().send_noted(origin, command, note) {
                // The queue is full: this one and all behind it wait, so
                // their order holds.
                stuck.push((origin, command));
                break;
            }
        }
        stuck.extend(pending);
        let (kept, dropped) = command_backlog::trim(stuck, command_backlog::CAP, |(_, c)| c);
        let load = kept.iter().any(|(_, c)| command_backlog::is_load(c));
        let report = self.queue_burst.note(kept.len(), load, dropped);
        self.backlog = kept;
        match report {
            Some(command_backlog::Report::Started { waiting, load }) => {
                log::warn!("command queue full, {waiting} commands wait for room");
                if load {
                    toast::warning(i18n::tr(
                        "The audio engine is not taking commands: the track loads when it answers.",
                    ));
                }
            }
            Some(command_backlog::Report::Ended { dropped }) => {
                log::info!("command queue takes commands again, {dropped} dropped meanwhile");
            }
            None => {}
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
        let quit = Instant::now();
        let step = |name: &str, since: &mut Instant| {
            log::info!("quit: {name} {} ms", since.elapsed().as_millis());
            *since = Instant::now();
        };
        let mut t = Instant::now();
        addon::quit();
        step("addons", &mut t);
        // Before the box goes: the Launchpad gives its live control back.
        self.launchpads.quit();
        step("Launchpad", &mut t);
        #[cfg(any(target_os = "macos", windows))]
        self.dn2.leave();
        step("DN2", &mut t);
        self.leave_screens();
        step("screens", &mut t);
        self.finish_recording();
        step("recording", &mut t);
        self.finish_loop_saves();
        step("loops", &mut t);
        self.close_history();
        step("history", &mut t);
        self.browser.clear_guest_stems();
        step("guest stems", &mut t);
        self.session_files.clear();
        step("session files", &mut t);
        if self.persist {
            self.save_status();
            step("status", &mut t);
            log::info!("quit: app drop {} ms", quit.elapsed().as_millis());
            // Quitting from the macOS Dock ends the process right after this
            // drop, so `main` never gets to close the log.
            support::log::close();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        // Only the iOS window is set up from it.
        #[cfg(not(target_os = "ios"))]
        let _ = frame;
        if cfg!(target_os = "ios") {
            self.publish_memory_counters();
        }
        #[cfg(target_os = "ios")]
        ios_window::configure(
            frame,
            phone::is_phone(ui.ctx().viewport_rect().size() * ui.ctx().zoom_factor()),
        );
        // A bug in one frame must not close the app mid-set: the audio plays
        // on and the next frame runs.
        if !support::crash::survive(|| self.frame(ui)) {
            toast::error(i18n::tr(
                "Something went wrong on screen; the audio plays on. See the log.",
            ));
        }
        // Esc that nothing on screen took leaves full screen.
        if escape::went_to(ui.ctx()) == Some(escape::Layer::FullScreen) {
            self.full_screen.switch("Esc");
        }
        self.full_screen.sync(ui.ctx());
    }

    /// Runs before each frame, and alone while the window is hidden.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.guard_hidden_quit(ctx);
        if !support::crash::survive(|| self.run_while_hidden(ctx)) {
            log::error!("a step failed while the window was hidden");
        }
    }

    /// Wheel scrolling without smoothing (`wheel`), and two fingers on a
    /// waveform (`two_fingers`).
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let line = ctx.options(|o| o.input_options.line_scroll_speed);
        raw_input.events = wheel::unsmoothed(std::mem::take(&mut raw_input.events), line);
        // The press that woke a sleeping app reaches the screen built for it.
        let replay = self.idle.take_replay();
        raw_input.events.splice(0..0, replay);
        let areas = two_fingers::offered(ctx);
        raw_input.events =
            self.fingers
                .follow(std::mem::take(&mut raw_input.events), &areas, |at| {
                    ctx.layer_id_at(at)
                });
    }
}

impl App {
    /// Whether something on screen moves on its own, so frames come at the
    /// screen's refresh: a deck plays or loads, or a box plays on an
    /// Overbridge deck (its engine deck is not "playing", but its recorded
    /// waveform scrolls as the box plays).
    pub(crate) fn something_moves(&self, state: &EngineState) -> bool {
        state.decks.iter().any(|d| d.playing)
            || self.dn2.playing.iter().any(|p| *p)
            || self.decks.iter().any(DeckView::is_busy)
    }

    /// What the log's memory line says about the decks and the background work.
    fn publish_memory_counters(&self) {
        let mut counters = self.browser.work_counters();
        for deck in &self.decks {
            counters.decks_loading += usize::from(deck.is_busy());
            if let Some((track, _)) = deck.audio() {
                counters.decks_loaded += 1;
                counters.deck_audio_bytes += std::mem::size_of_val(track.samples()) as u64;
            } else if let Some(bytes) = deck.streamed_bytes() {
                counters.decks_loaded += 1;
                counters.deck_audio_bytes += bytes as u64;
            }
        }
        memory::publish(counters);
    }

    fn browser_preferences(&mut self) {
        self.browser.set_analysis_defaults(
            self.settings.analysis_options().bpm_range,
            self.settings.auto_analyze_import,
        );
        self.browser.set_fill_hotcues(self.settings.fill_hotcues);
        // The model the Performance page's limit gives (the person's choice,
        // else the test's, else the memory rule): the one quality every
        // separation uses.
        let effective = self.device_test.effective();
        fades_separate::set_preference(device_test::apply::stems_preference(effective));
        self.browser
            .stem_jobs_mut()
            .follow_quality(device_test::apply::effective_quality(effective));
        self.browser
            .set_music_place(storage::folders::Chosen::of(&self.settings));
        self.browser.set_stem_dirs(crate::stems::StemDirs {
            // iOS keeps stems in the cache only, which is then also where
            // new ones go.
            own: if stems::KEEPS_FILES {
                storage::folders::stems(&self.settings)
            } else {
                crate::realtime_stems::cache_dir()
            },
            earlier: if stems::KEEPS_FILES {
                storage::folders::earlier_stems(&self.settings)
            } else {
                Vec::new()
            },
            theirs: self.settings.foreign_stems_dir.clone(),
            beside_track: self.settings.stems_beside_track && stems::KEEPS_FILES,
            cache: Some(crate::realtime_stems::cache_dir()),
        });
        self.browser.set_beat_model((self.beat_model)());
    }

    /// What the browser is told each frame, whether it is drawn under the
    /// decks or in the compact hub's panel: the decks' tracks and facts, the
    /// key display and the preferences. Returns which decks play and the
    /// master deck's track.
    fn prepare_browser(
        &mut self,
        state: &EngineState,
    ) -> ([bool; DECKS], Option<suggest_panel::Master>) {
        let playing = std::array::from_fn(|d| state.decks[d].playing);
        let master = self.suggestion_master(state);
        self.browser
            .set_loaded(self.decks.iter().filter_map(DeckView::track_id).collect());
        let tracks = std::array::from_fn(|d| self.decks.get(d).and_then(DeckView::track_id));
        self.browser.set_decks(
            crate::matching::deck_facts(state, tracks),
            self.settings.deck_count,
        );
        self.browser.set_decks_in_use(self.decks_in_use());
        self.browser.set_sample_decks(std::array::from_fn(|d| {
            self.decks.get(d).is_some_and(|v| v.sample_deck.is_some())
        }));
        let keys = self.key_view(state);
        for deck in &mut self.decks {
            deck.set_key_notation(keys.notation);
        }
        self.browser.set_key_view(keys);
        self.browser.set_preview_state(&state.preview);
        self.browser_preferences();
        (playing, master)
    }

    #[allow(clippy::too_many_lines)]
    fn frame(&mut self, ui: &mut Ui) {
        // On battery and idle for long, the app sleeps (`idle_sleep`): the
        // frame is then a quiet screen and ends here.
        if self.idle_gate(ui) {
            return;
        }
        let ctx = ui.ctx().clone();
        phone::sync(&ctx, self.compact_hub());
        self.sync_cover_colours(&ctx);
        self.watchdog_begin();
        // The next frame is counted from this one's start (`repaint`).
        repaint::set_frame(&ctx, self.separating());
        self.undo.begin_frame(&ctx);
        let learning = self.controls.as_ref().is_some_and(Controls::learning);
        learn_mode::begin_frame(&ctx, learning);
        self.find_key(&ctx, learning);
        // Where this frame's Esc goes: one layer, the topmost (`escape`).
        let own = [
            (learning, escape::Layer::Learn),
            (self.browser.previewing(), escape::Layer::Preview),
            (self.full_screen.is_on(), escape::Layer::FullScreen),
        ];
        let own: Vec<escape::Layer> = own
            .into_iter()
            .filter_map(|(o, l)| o.then_some(l))
            .collect();
        let esc = escape::begin(&ctx, &own);
        // Esc stops a preview and closes its panel.
        if esc == Some(escape::Layer::Preview) {
            let stop = self.browser.unload_preview();
            self.handle_browser_actions(vec![stop]);
        }
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.tick(&ctx);
        }
        self.settings.wave_style(&theme::get(&ctx)).set(&ctx);
        waveform::WaveStyle::set_overview_mode(&ctx, self.settings.overview_wave_mode);
        waveform::PaletteChoice {
            palette: self.settings.wave_palette,
            custom: self.settings.wave_custom,
        }
        .set(&ctx);
        self.poll_decks();
        self.watchdog_phase(watchdog::Phase::Input);
        self.gestures.begin(self.outbox.len());
        self.handle_input(&ctx);
        self.gestures.end(self.outbox.len());
        self.flush();
        self.serve_engine();
        let state = self.engine_state();
        self.watchdog_audio(&state);
        for line in self.deck_watch.observe(&state, Instant::now()) {
            log::info!("{line}");
        }
        self.watchdog_phase(watchdog::Phase::Controls);
        self.note_playing(&state);
        self.watchdog_phase(watchdog::Phase::Sync);
        self.update_move(&ctx);
        self.tick_wifi_sync(&ctx);
        self.watchdog_phase(watchdog::Phase::Controls);
        for (deck, playing) in self.decks.iter_mut().zip(self.playing) {
            if !playing {
                deck.clear_notice(deck_informer::Key::DeckLocked);
            }
        }
        let now = std::time::Instant::now();
        let master_tempo = state
            .sync
            .master
            .and_then(|m| state.decks.get(m))
            .map(|d| d.tempo);
        let mut scaling = false;
        for (deck, deck_state) in self.decks.iter_mut().zip(&state.decks) {
            deck.follow_playhead(deck_state, now);
            scaling |= deck.follow_master(deck_state, master_tempo, now);
        }
        if scaling {
            // At the moving content's pace: while stems separate, the
            // scale's glide does not draw every refresh.
            repaint::moving(&ctx);
        }
        self.follow_hardware_main();
        self.handle_controls(&ctx, &state);
        self.move_by_fingers(&state);
        // The controllers' commands go now, not after the frame's drawing.
        self.flush_with_controls();
        self.update_undo(&ctx);
        self.sync_pad_modes(&state);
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
        #[cfg(not(target_os = "ios"))]
        self.offer_bridge_firmware(&ctx);
        #[cfg(all(target_os = "ios", feature = "accessory"))]
        fades_control::kontrol::accessory::allow(!self.settings.bridge_box_only);
        self.ask_load_over(&ctx);
        self.update_device_test(&ctx, &state);
        self.update_setup(&ctx);
        self.sample_save_dialogs(&ctx);
        self.set_import_dialog(&ctx);
        self.poll_takes(&ctx, &state);
        dialog::set_repaint(&ctx);
        dialog::Then::finish(self, |app| &mut app.dialog);
        self.browser.finish_dialog();
        if let Some(controls) = &mut self.controls {
            controls.finish_dialog();
        }

        self.watchdog_phase(watchdog::Phase::Panels);
        // The drawing pass: what its controls send is the User's.
        self.gestures.begin(self.outbox.len());
        let t = theme::get(&ctx);
        let bar = egui::Frame::new()
            .fill(t.surface)
            .inner_margin(egui::Margin::symmetric(12, app::bar_rows::MARGIN));
        // The compact hub runs every screen to the foot of the window (its
        // controls stay above the home indicator: `hub_foot`).
        let setup = self.full_page();
        let full_foot = setup || !self.compact_hub();
        self.keep_out_of_safe_area(ui, &state, full_foot);
        if !self.compact_hub() && !setup {
            // In the strip beside a laptop's camera when it can be there.
            if !self.strip_bar(ui, &state) {
                Panel::top("top")
                    .frame(bar)
                    .show(ui, |ui| self.top_bar(ui, &state));
            }
        }
        // The compact hub has no status row: its text would not fit a touch screen.
        let status_height = if self.compact_hub() || setup {
            0.0
        } else {
            Panel::bottom("status")
                .frame(bar.inner_margin(egui::Margin::symmetric(12, 3)))
                .show(ui, |ui| self.status_row(ui))
                .response
                .rect
                .height()
        };
        let room = ui.available_rect_before_wrap();
        let browser_height;
        // The decks' block ends where the plan puts it this frame: a deck
        // that changed moves the browser in the same frame.
        // The two decks of a row share one layout: a click on one shows on
        // both in the same frame.
        self.share_deck_layout();
        self.share_strips();
        if self.decks_top > 0.0 {
            self.prepare_mixer(&state);
            self.decks_room = room.bottom() - self.decks_top - GAP - BROWSER_MIN;
            self.size_strips(&ctx, room.width());
            self.decks_bottom = self.decks_top + self.layout_plan(room.width()).height;
        }
        // The browser always shows (in the compact hub, its panel opens beside the mixer).
        if setup {
            if self.moving.is_idle() {
                self.setup_frame(ui, &state);
            } else {
                self.move_frame(ui, &state);
            }
        } else if self.compact_hub() {
            self.hub_frame(ui, &state);
        } else {
            self.hub_decks_end();
            self.watchdog_phase(watchdog::Phase::Browser);
            {
                let browser = if self.decks_hidden() {
                    room.height()
                } else {
                    (room.bottom() - self.decks_bottom - GAP).max(BROWSER_MIN)
                };
                browser_height = browser;
                let (playing, master) = self.prepare_browser(&state);
                self.browser
                    .set_matches_bar(self.settings.cards_shown(false));
                let browser_panel = Panel::bottom("browser")
                    .frame(
                        egui::Frame::new()
                            .fill(t.surface)
                            .inner_margin(egui::Margin::symmetric(10, 8)),
                    )
                    .resizable(false)
                    .exact_size(browser)
                    .show(ui, |ui| {
                        let actions =
                            self.browser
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
                    let visible =
                        (room.bottom() - browser_height - GAP - ui.cursor().top()).max(80.0);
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
        }
        self.bend_by_finger(&state);
        self.gestures.end(self.outbox.len());
        self.watchdog_phase(watchdog::Phase::Background);
        self.background_work(ui.ctx(), &state);
        self.track_played_state(&state);
        self.list_recorded_tracks(&state);
        self.watchdog_phase(watchdog::Phase::Windows);
        self.gestures.begin(self.outbox.len());
        self.preferences(&ctx);
        self.addon_frame(&ctx);
        self.crash_prompt(&ctx);
        self.reset_prompt(&ctx);
        self.box_snapshot_prompt(&ctx);
        self.dn2_editor_window(&ctx);
        self.browser.trash_prompt(&ctx);
        self.recording_prompt(&ctx);
        self.set_prompt(&ctx);
        self.takes_popup(&ctx);
        self.update_prompts(&ctx, &state);
        self.addon_file_prompts(&ctx);
        self.about_box(&ctx);
        self.palette_editor.window(&ctx, &mut self.settings);
        if let Some(gallery) = &mut self.gallery {
            gallery.show(&ctx);
        }
        if let Some(message) = self.browser.take_message() {
            toast::info(message);
        }
        toast::show(&ctx, status_height);
        // Last: learn mode greys everything drawn before it, toasts too.
        if let Some(controls) = &mut self.controls {
            let targets = learn_mode::take_targets(&ctx);
            learn_mode::overlay::show(&ctx, controls, &mut self.learn_view, &targets);
        }
        self.gestures.end(self.outbox.len());
        self.flush_with_controls();
        escape::end(&ctx);

        let busy = self.something_moves(&state);
        repaint::pace(repaint::Activity {
            moving: busy,
            separating: self.separating(),
        })
        .request(&ctx);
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
