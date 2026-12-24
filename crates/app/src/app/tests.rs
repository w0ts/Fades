use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use fades_control::{Action, Trigger};
use fades_engine::{KeylockEngine, Renderer, SLOTS};

use crate::App;

mod about;
mod add_to_list;
mod addon_list;
mod audio_device;
mod audio_rest;
mod auto_box;
mod automix;
mod background_jobs;
mod background_pace;
mod backup;
mod bar_one;
mod beat_grids;
mod big_view_key;
mod box_colour;
mod box_picker;
mod busy_model;
mod calm_screen;
mod cd_shape;
mod centre;
mod clock_gate;
mod collections;
mod contrast;
mod cover_tint;
mod cues;
mod deck_drag;
mod deck_loads;
mod deck_memory;
mod direct;
mod discard_received;
mod dn2_clock_jumps;
mod dn2_deck;
#[cfg(any(target_os = "macos", windows))]
mod dn2_editor;
#[cfg(any(target_os = "macos", windows))]
mod dn2_firmware;
mod dn2_master;
mod dn2_phase;
mod dn2_snapshots;
#[cfg(any(target_os = "macos", windows))]
mod dn2_snapshots_dn2d;
mod drop_on_deck;
mod dvs_calibration;
mod dvs_deck;
mod dvs_log;
mod dvs_meter;
mod dvs_page;
mod dvs_popup;
mod dvs_tempo;
mod dvs_transport;
mod editor_zoom;
mod external_mixer;
mod fades_sync;
mod fades_sync_rounds;
mod favorite_drops;
mod find_key;
mod fluid;
mod folders;
mod four_lanes;
mod frame_cost;
mod front_page;
mod fx_menu;
mod fx_mode;
mod fx_row;
mod fx_row_key;
mod fx_setup;
mod guest_next;
mod guests;
mod harder_grids;
mod hub;
mod idle_sleep;
mod inputs_demand;
mod jog_wheel;
mod keep_awake;
mod launchpad;
mod layout;
mod learn_mode;
mod learn_script;
mod learn_tags;
mod library_slim;
mod library_tabs;
mod live_input;
mod live_key;
mod live_stems_move;
mod live_stems_note;
mod load_over;
mod load_resets;
mod loop_marks;
mod matching_stats;
mod mixer_menu;
mod next_cue_warning;
mod next_wash;
mod notch_bar;
mod off_features;
#[cfg(any(target_os = "macos", windows))]
mod overbridge_page;
mod pad_mode;
mod pad_move;
mod pane_icons;
mod phone_steady;
mod played_dim;
mod playlist_notes;
mod popups;
mod rec_confirm;
mod received_music;
mod remote_lists;
mod removed_preferences;
mod row_edges;
mod s4mk2;
mod scrub;
mod section_lanes;
mod session_files;
mod set_capture;
mod set_confirm;
mod set_playback;
mod set_playback_controls;
mod set_playback_cues;
mod set_playback_outside;
mod set_playback_stems;
mod set_playback_take;
mod set_playback_views;
mod set_recording;
mod setup;
mod shared_lists;
mod small_deck_strips;
mod start_synced;
mod status_row;
mod stem_glow;
mod stem_knobs;
mod stem_square;
mod stem_wash;
mod stems_to_come;
mod storage_move;
mod stream_decks;
mod strip_size;
mod tagging_page;
mod tempo_fold;
mod timecode;
mod title_bar;
mod track_editor;
mod track_lists;
mod track_sections;
mod tree_order;
mod tree_rows;
mod two_fingers;
mod undo;
mod wake_up;
mod wifi_send;
mod wifi_share;
mod zoom_buttons;

/// A test's own folder, empty when the test starts and gone when it ends.
struct TestDir(PathBuf);

impl TestDir {
    /// The folder of test `name` in this process. A process id comes back
    /// (quickly on Windows), so what an earlier process left under the same
    /// name is cleared first: a test never starts on another's files. Tests
    /// that share a name run side by side, so each folder also gets a number
    /// of its own in the process.
    fn fresh(name: &str) -> Self {
        static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("fades-app-{name}-{}-{n}", std::process::id()));
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => panic!("a leftover test folder {} stays: {e}", dir.display()),
        }
        std::fs::create_dir_all(&dir).expect("the test folder");
        Self(dir)
    }
}

impl std::ops::Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Harness {
    /// The app and the engine's renderer are over 50 KB each: boxed, the
    /// harness stays small as the test helpers hand it back by value (an
    /// unoptimised build copies it in every frame on the way, and a test
    /// thread's stack is 2 MiB).
    app: Box<App>,
    renderer: Box<Renderer>,
    ctx: egui::Context,
    /// After `app`: dropped once the app has closed its files (Windows
    /// cannot delete a file that is open).
    dir: TestDir,
    /// The window's size.
    screen: egui::Vec2,
    /// The textures the frames hand over, kept for a picture
    /// (`crate::test_pictures`) once asked for.
    textures: Option<crate::test_pictures::Textures>,
}

impl Harness {
    fn new(name: &str) -> Self {
        let dir = TestDir::fresh(name);
        let (mut app, renderer) = App::offline();
        app.settings.recordings_dir = dir.join("Recordings");
        app.settings.stems_dir = dir.join("Stems");
        app.settings.samples_dir = dir.join("Samples");
        app.settings.foreign_stems_dir = None;
        Self {
            app: Box::new(app),
            renderer: Box::new(renderer),
            ctx: egui::Context::default(),
            dir,
            screen: egui::vec2(1500.0, 860.0),
            textures: None,
        }
    }

    /// The big view in each deck and the decks apart, for the tests about
    /// that look (the app starts with the two decks of a row interleaved
    /// above them).
    fn big_view_in_decks(&mut self) {
        let parts = crate::deck_view::DeckParts::default()
            .with_position(crate::deck_view::WaveAbove::Off)
            .with_paired_lanes(false);
        self.app.settings.deck_parts = [parts; fades_engine::DECKS];
        self.app.restore_deck_layouts();
    }

    fn frame(&mut self) {
        let mut out = vec![0.0; 2 * 512];
        self.renderer.render(&mut out, 2, None);
        self.ui_frame();
    }

    /// The audio goes on and the window is minimized: no frame is drawn.
    fn hidden_frame(&mut self) {
        let mut out = vec![0.0; 2 * 512];
        self.renderer.render(&mut out, 2, None);
        let app = &mut self.app;
        drop(self.ctx.run_logic(&jog_wheel::hidden(true), |ctx| {
            app.run_while_hidden(ctx);
        }));
    }

    /// A frame of the interface alone, the audio left to the test.
    fn ui_frame(&mut self) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.screen)),
            ..egui::RawInput::default()
        };
        let app = &mut self.app;
        let output = self.ctx.run_ui(input, |ui| app.frame(ui));
        self.keep_textures(output.textures_delta);
    }

    /// A frame's textures: kept when a picture is to be taken.
    fn keep_textures(&mut self, mut delta: egui::TexturesDelta) {
        match &mut self.textures {
            Some(textures) => textures.take(delta),
            None => delta.clear(),
        }
    }

    fn press_key(&mut self, key: egui::Key) {
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..egui::RawInput::default()
        };
        let app = &mut self.app;
        let output = self.ctx.run_ui(input, |ui| app.frame(ui));
        self.keep_textures(output.textures_delta);
    }

    /// A key pressed and let go, as a keyboard sends it.
    fn tap_key(&mut self, key: egui::Key) {
        self.press_key(key);
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..egui::RawInput::default()
        };
        let app = &mut self.app;
        let output = self.ctx.run_ui(input, |ui| app.frame(ui));
        self.keep_textures(output.textures_delta);
    }

    fn until(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        let start = Instant::now();
        while !done(&self.app) {
            assert!(start.elapsed() < WAIT, "timed out: {what}");
            self.frame();
            pause();
        }
    }

    fn until_engine(&mut self, what: &str, done: impl Fn(&fades_engine::EngineState) -> bool) {
        let start = Instant::now();
        while !done(&self.app.engine_state()) {
            assert!(start.elapsed() < WAIT, "timed out: {what}");
            self.frame();
            pause();
        }
    }

    /// Waits until deck `d` holds the grid its view gave it last, and that
    /// grid passes `done`: the engine and the view count on the same map.
    fn until_grid(&mut self, d: usize, what: &str, done: impl Fn(&fades_engine::Grid) -> bool) {
        let start = Instant::now();
        loop {
            let state = self.app.engine_state().decks[d];
            let view = self.app.view(d);
            if view.grid_applied(&state) && view.grid(&state).is_some_and(&done) {
                return;
            }
            assert!(start.elapsed() < WAIT, "timed out: {what}");
            self.frame();
            pause();
        }
    }

    /// Deck `d`'s grid as its view draws it.
    fn grid(&mut self, d: usize) -> Option<fades_engine::Grid> {
        let state = self.app.engine_state().decks[d];
        self.app.view(d).grid(&state).cloned()
    }

    fn press(&mut self, action: Action) {
        let state = self.app.engine_state();
        self.app.execute(action, Trigger::Press, &state);
        self.app.flush();
    }

    fn tracks(&mut self, names: &[&str]) -> Vec<i64> {
        let files: Vec<PathBuf> = names.iter().map(|n| silent_wav(&self.dir, n)).collect();
        self.app.browser.add_files(&files)
    }
}

fn silent_wav(dir: &Path, name: &str) -> PathBuf {
    wav_from(dir, name, None)
}

fn wav_from(dir: &Path, name: &str, sound: Option<u32>) -> PathBuf {
    let mut samples = vec![0i16; 2 * RATE as usize];
    if let Some(from) = sound {
        samples[2 * from as usize..].fill(8000);
    }
    write_wav(dir, name, &samples)
}

const RATE: u32 = 44_100;

/// How long a test waits for what happens on other threads (a load, an
/// analysis). Generous: the tests run unoptimised, many at once, on shared
/// CI runners with few cores (one stem load there took over 30 s), and a
/// test that waits for nothing only fails once this has passed.
const WAIT: Duration = Duration::from_secs(300);

/// Between two looks at what another thread does: a test that waits without
/// it keeps a core busy, which the work it waits for may need.
fn pause() {
    std::thread::sleep(Duration::from_millis(5));
}

/// Writes interleaved stereo 16-bit samples at `RATE`.
fn write_wav(dir: &Path, name: &str, samples: &[i16]) -> PathBuf {
    use crate::recorder::wav::{Pcm as Format, header};
    let path = dir.join(format!("{name}.wav"));
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut wav = header(Format::Pcm16, RATE, u32::try_from(data.len()).unwrap());
    wav.extend_from_slice(&data);
    std::fs::write(&path, wav).unwrap();
    path
}

#[test]
fn load_next_loads_the_row_after_the_selection_into_the_deck() {
    let mut h = Harness::new("load-next");
    h.tracks(&["A", "B", "C"]);
    h.frame();
    let first = h.app.browser.step_selection(1).unwrap();
    h.press(Action::LoadNext { deck: 0 });
    let next = h.app.browser.selected().unwrap();
    assert_ne!(next, first, "the selection moved on");
    h.until("deck A loads it", |app| {
        app.decks[0].track_id() == Some(next)
    });
    h.press(Action::LoadPrevious { deck: 1 });
    assert_eq!(h.app.browser.selected(), Some(first));
    h.until("deck B loads the first", |app| {
        app.decks[1].track_id() == Some(first)
    });
}

#[test]
fn a_hotcue_set_on_a_deck_shows_in_the_preview_column() {
    let mut h = Harness::new("hotcue");
    let id = h.tracks(&["A"])[0];
    h.app.load_from_library(0, id);
    h.until("deck A loads", |app| app.decks[0].track_id() == Some(id));
    h.until("the length is known", |app| {
        app.browser
            .library_track(id)
            .is_some_and(|t| t.duration_s.is_some())
    });
    h.until_engine("the engine has the track", |state| state.decks[0].loaded);
    h.frame();
    assert!(h.app.browser.cue_marks(id).is_empty());
    h.press(Action::Hotcue { deck: 0, slot: 0 });
    h.until("the hotcue is stored", |app| {
        app.browser
            .library_cues(id)
            .iter()
            .any(|c| c.hotcue == Some(0))
    });
    let marks = h.app.browser.cue_marks(id);
    assert_eq!(marks.len(), 1, "the browser read the new cue");
    assert_eq!(marks[0].hotcue, Some(1));
}

#[test]
fn section_cues_reach_the_deck_holding_the_track() {
    let mut h = Harness::new("section-cues");
    let id = h.tracks(&["A"])[0];
    h.app.load_from_library(0, id);
    h.until("deck A loads", |app| app.decks[0].track_id() == Some(id));
    h.until_engine("the engine has the track", |state| state.decks[0].loaded);
    let found = [crate::track_sections::Section {
        start_s: 1.0,
        name: "Drop".into(),
        kind: Some(fades_analysis::section_map::PartKind::Drop),
        cue: None,
    }];
    let cues = crate::section_cues::plan(&[], &found, 120.0, &[]).expect("a new cue");
    h.app.apply_section_cues(&[(id, cues)]);
    h.frame();
    assert_eq!(
        h.app.decks[0].cues().map(|c| c.hotcues()[0].is_some()),
        Some(true),
        "the deck's cue list took the new hotcue"
    );
    h.until_engine("the engine has the hotcue", |state| {
        state.decks[0].hotcues[0].is_some()
    });
}

#[test]
fn a_switched_off_feature_ignores_its_controller_action() {
    let mut h = Harness::new("feature-off");
    h.app.settings.features = h
        .app
        .settings
        .features
        .with(crate::features::Feature::ExternalSync, false);
    h.press(Action::ClockSend);
    assert!(!h.app.midi_clock.send, "the clock stays off");
    h.app.settings.features = crate::features::Features::default();
    h.press(Action::ClockSend);
    assert!(h.app.midi_clock.send, "switched on, the clock is sent");
    h.press(Action::ClockSend);
}

#[test]
fn a_recording_joins_audio_recordings() {
    let mut h = Harness::new("record");
    h.press(Action::RecordStop);
    assert!(h.app.recorder.recording());
    for _ in 0..20 {
        h.frame();
    }
    h.press(Action::RecordStop);
    h.until("the file reaches the browser", |app| {
        !app.browser.recorded_tracks().is_empty()
    });
    let tracks = h.app.browser.recorded_tracks();
    let row = h.app.browser.library_track(tracks[0]).unwrap();
    assert!(row.title.starts_with("Recording_"), "{}", row.title);
    assert!(Path::new(&row.path).starts_with(h.dir.join("Recordings")));
}

#[test]
fn a_saved_loop_joins_loops_with_its_tempo() {
    let mut h = Harness::new("save-loop");
    h.app.loop_capture = Some(crate::app::LoopCopyFor::Save);
    let copy = fades_engine::loop_recorder::LoopCopy {
        frames: vec![[0.25, -0.25]; 4_000],
        bpm: 125.0,
        rate: 8_000,
    };
    h.app.finish_loop_capture(&copy);
    assert_eq!(h.app.loop_capture, None);
    assert!(h.app.browser.loop_tracks().is_empty(), "still written");
    h.until("the loop is listed", |app| {
        !app.browser.loop_tracks().is_empty()
    });
    let tracks = h.app.browser.loop_tracks();
    assert_eq!(tracks.len(), 1);
    let row = h.app.browser.library_track(tracks[0]).unwrap();
    assert!(row.title.starts_with("Loop Recorder "), "{}", row.title);
    assert!(Path::new(&row.path).starts_with(h.dir.join("Samples")));
    assert_eq!((row.bpm, row.grid_anchor_s), (Some(125.0), Some(0.0)));
    let back = fades_decode::decode_file(Path::new(&row.path)).unwrap();
    assert_eq!(back.frames(), 4_000, "exactly the loop");
}

#[test]
fn a_deck_loop_is_saved_as_a_loop() {
    use crate::sample_view::LoopDrag;
    use fades_engine::{Command, DeckCommand};

    let mut h = Harness::new("save-deck-loop");
    let id = h.tracks(&["Bass"])[0];
    h.app.load_from_library(0, id);
    h.until_engine("deck A has the track", |s| s.decks[0].loaded);
    h.app.save_loop_from(LoopDrag::Deck(0));
    assert_eq!(h.app.browser.loop_tracks(), Vec::<i64>::new());
    h.app
        .outbox
        .push(Command::Deck(0, DeckCommand::AutoLoop { beats: 1.0 }));
    h.app.flush();
    h.until_engine("the loop is on", |s| s.decks[0].loop_active);
    h.app.save_loop_from(LoopDrag::Deck(0));
    // As the app does before it closes.
    h.app.finish_loop_saves();
    let tracks = h.app.browser.loop_tracks();
    assert_eq!(tracks.len(), 1);
    let row = h.app.browser.library_track(tracks[0]).unwrap();
    assert!(row.title.starts_with("Bass 20"), "{}", row.title);
    assert!(Path::new(&row.path).starts_with(h.dir.join("Samples")));
    assert!(
        (row.duration_s.unwrap() - 0.5).abs() < 1e-2,
        "1 beat at 120"
    );
}

fn factory_stem_copy(dir: &Path) -> Option<PathBuf> {
    let source = std::fs::read_dir(fades_formats::env::var_os("FADES_STEM_FILES")?)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| crate::stems::is_stem_file(p))?;
    let copy = dir.join("Factory.stem.mp4");
    std::fs::copy(source, &copy).ok()?;
    Some(copy)
}

#[test]
fn a_stem_file_loads_as_stems_or_as_a_track() {
    let mut h = Harness::new("stems");
    let Some(file) = factory_stem_copy(&h.dir) else {
        return;
    };
    let id = h.app.browser.add_files(&[file])[0];
    h.app.load_from_library(0, id);
    h.until_engine("deck A plays stems", |s| s.decks[0].stems);
    let stems = h.app.decks[0].stem_feedback().expect("a stem deck");
    assert!(stems.iter().all(|s| !s.muted && s.colour != [0; 3]));
    h.press(Action::Stem {
        deck: 0,
        stem: 2,
        part: fades_control::StemPart::Mute,
    });
    assert!(h.app.decks[0].stem_feedback().unwrap()[2].muted);
    h.app
        .load_from_library_as(1, id, crate::stems::LoadAs::Track);
    h.until_engine("deck B plays the track", |s| s.decks[1].loaded);
    assert!(!h.app.engine_state().decks[1].stems);
    assert_eq!(h.app.decks[1].stem_feedback(), None);
}

/// A track (sounding from frame `sound`, so each one has its own hash) and
/// where its stems go in `base`, by the track's hash.
fn track_with_stem_place(
    h: &mut Harness,
    name: &str,
    sound: u32,
    place: fn(&Path, [u32; 4]) -> PathBuf,
    base: &Path,
) -> (i64, PathBuf) {
    let wav = wav_from(&h.dir, name, Some(sound));
    let id = h.app.browser.add_files(std::slice::from_ref(&wav))[0];
    let hash = fades_library::storage::track_hash(None, &wav).unwrap();
    h.app
        .browser
        .library()
        .unwrap()
        .set_stem_hash(id, Some(hash))
        .unwrap();
    (id, place(base, hash))
}

/// Stems for the tracks of the separation tests, separated by the stand-in.
fn stand_in_stems(h: &mut Harness) {
    let model = h.dir.join("model.onnx");
    std::fs::write(&model, b"stand-in").unwrap();
    let mut jobs = crate::stem_jobs::StemJobs::new(model);
    jobs.stand_in(crate::stem_jobs::stand_in);
    *h.app.browser.stem_jobs_mut() = jobs;
}

fn load_and_play_stems(h: &mut Harness, id: i64) {
    h.app.load_from_library(0, id);
    h.until("deck A loads", |app| {
        app.decks[0].track_id() == Some(id) && !app.decks[0].is_busy()
    });
    h.until_engine("deck A plays stems", |s| {
        s.decks[0].stems && s.decks[0].loaded
    });
}

#[test]
fn stale_generated_stems_play_at_once_and_are_separated_again_behind() {
    if !fades_separate::supported() {
        return;
    }
    let mut h = Harness::new("stale-stems");
    stand_in_stems(&mut h);
    let own = h.dir.join("Stems");
    let (id, stems) = track_with_stem_place(
        &mut h,
        "stale",
        100,
        fades_library::storage::own_stem_file,
        &own,
    );
    crate::stems::write_stale(&stems, RATE as usize);
    h.frame();
    assert_eq!(h.app.browser.generated_stems(id), Some(stems.clone()));
    load_and_play_stems(&mut h, id);
    h.until("the stems are separated again", |app| {
        app.browser.stem_jobs().is_idle() && !crate::stems::stale(&stems)
    });
    h.frame();
    assert_eq!(
        crate::stems::separated_by(&stems),
        Some(fades_separate::separation()),
        "replaced in place by the current separation"
    );
    assert_eq!(h.app.browser.generated_stems(id), Some(stems.clone()));
    let state = h.app.engine_state();
    assert!(state.decks[0].stems && state.decks[0].loaded, "plays on");
    assert!(
        h.app.decks[0].growing().is_none(),
        "the lanes keep the stems loaded"
    );
    let before = std::fs::read(&stems).unwrap();
    h.app
        .load_from_library_as(1, id, crate::stems::LoadAs::Stems);
    h.until_engine("deck B plays the new stems", |s| s.decks[1].stems);
    h.frame();
    assert!(
        h.app.browser.stem_jobs().is_idle(),
        "current: nothing to do"
    );
    assert_eq!(std::fs::read(&stems).unwrap(), before);
}

#[test]
fn current_or_foreign_stems_and_no_model_separate_nothing() {
    if !fades_separate::supported() {
        return;
    }
    let mut h = Harness::new("stems-kept");
    let theirs = h.dir.join("Theirs");
    h.app.settings.foreign_stems_dir = Some(theirs.clone());
    let own = h.dir.join("Stems");
    let storage = fades_library::storage::own_stem_file;
    let (stale, stale_file) = track_with_stem_place(&mut h, "stale", 100, storage, &own);
    crate::stems::write_stale(&stale_file, RATE as usize);
    let (current, current_file) = track_with_stem_place(&mut h, "current", 200, storage, &own);
    crate::stems::write_stale(&current_file, RATE as usize);
    let mut file =
        fades_formats::bstem::StemFile::parse(&std::fs::read(&current_file).unwrap()).unwrap();
    file.header.separation = Some(fades_separate::separation());
    std::fs::write(&current_file, file.to_bytes().unwrap()).unwrap();
    let foreign = fades_library::storage::stem_file;
    let (theirs_id, theirs_file) = track_with_stem_place(&mut h, "theirs", 300, foreign, &theirs);
    std::fs::create_dir_all(theirs_file.parent().unwrap()).unwrap();
    std::fs::write(&theirs_file, b"another application's stems").unwrap();
    h.frame();
    let unchanged = |path: &Path| std::fs::read(path).unwrap();
    let files = [&stale_file, &current_file, &theirs_file].map(|p| unchanged(p));

    load_and_play_stems(&mut h, stale);
    h.frame();
    assert!(
        !h.app.browser.stem_jobs().has_track(stale),
        "without the model the stale stems play as they are"
    );
    stand_in_stems(&mut h);
    load_and_play_stems(&mut h, current);
    h.app.load_from_library(0, theirs_id);
    h.until("deck A loads their stems", |app| {
        app.decks[0].track_id() == Some(theirs_id) && !app.decks[0].is_busy()
    });
    h.frame();
    assert!(h.app.browser.stem_jobs().is_idle(), "nothing queued");
    assert!(!h.app.browser.stem_jobs().has_track(current));
    assert!(!h.app.browser.stem_jobs().has_track(theirs_id));
    let now = [&stale_file, &current_file, &theirs_file].map(|p| unchanged(p));
    assert_eq!(now, files, "every file as it was");
}

#[test]
fn a_track_with_generated_stems_loads_them() {
    let mut h = Harness::new("generated");
    let Some(stems) = factory_stem_copy(&h.dir) else {
        return;
    };
    let wav = silent_wav(&h.dir, "plain");
    let id = h.app.browser.add_files(std::slice::from_ref(&wav))[0];
    let hash = fades_library::storage::track_hash(None, &wav).unwrap();
    h.app
        .browser
        .library()
        .unwrap()
        .set_stem_hash(id, Some(hash))
        .unwrap();
    let target = fades_library::storage::stem_file(&h.dir.join("Stems"), hash);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::rename(&stems, &target).unwrap();
    h.frame();
    assert_eq!(h.app.browser.generated_stems(id), Some(target));
    h.app.load_from_library(0, id);
    h.until_engine("deck A plays the generated stems", |s| s.decks[0].stems);
    h.app
        .load_from_library_as(1, id, crate::stems::LoadAs::Track);
    h.until_engine("deck B plays the track", |s| s.decks[1].loaded);
    assert!(!h.app.engine_state().decks[1].stems);
}

#[test]
fn jogging_a_synced_deck_leaves_its_phase_lock() {
    use fades_engine::{Command, SyncCommand};
    let mut h = Harness::new("jogsync");
    let mut state = h.app.engine_state();
    state.decks[1].playing = true;
    state.sync.synced[1] = true;
    h.app.outbox.clear();
    h.app
        .execute(Action::JogTurn { deck: 1 }, Trigger::Delta(0.2), &state);
    let released = |app: &App| {
        app.outbox
            .iter()
            .any(|c| matches!(c, Command::Sync(SyncCommand::ReleasePhase(1))))
    };
    assert!(released(&h.app), "the nudge is not pulled back");
    state.sync.synced[1] = false;
    h.app.outbox.clear();
    h.app
        .execute(Action::JogTurn { deck: 1 }, Trigger::Delta(0.2), &state);
    assert!(!released(&h.app));
}

#[test]
fn sync_pressed_on_a_controller_brings_a_deck_off_the_beat_back_in_sync() {
    use fades_engine::{Command, SyncCommand};
    let mut h = Harness::new("sync-press");
    let mut press = |synced, locked, phase| {
        let mut state = h.app.engine_state();
        state.sync.synced[1] = synced;
        state.sync.phase_locked[1] = locked;
        state.sync.phase[1] = phase;
        h.app.outbox.clear();
        h.app
            .execute(Action::Sync { deck: 1 }, Trigger::Press, &state);
        match h.app.outbox[..] {
            [Command::Sync(SyncCommand::SetSync(1, on))] => on,
            _ => panic!("{:?}", h.app.outbox),
        }
    };
    assert!(press(false, false, 0.0), "off: on");
    assert!(press(true, false, 0.2), "moved off the beat: in sync again");
    assert!(press(true, true, 0.2), "not on the beat yet: in sync again");
    assert!(!press(true, true, 0.0), "in sync: off");
}

#[test]
fn turning_the_ring_of_a_playing_deck_bends_it_a_little() {
    use fades_engine::{Command, DeckCommand};
    let mut h = Harness::new("jog-bend");
    let mut state = h.app.engine_state();
    state.decks[1].playing = true;
    h.app.outbox.clear();
    // A twentieth of a turn at the default settings: 0.08 s a turn.
    h.app
        .execute(Action::JogTurn { deck: 1 }, Trigger::Delta(0.05), &state);
    let nudges: Vec<f64> = h
        .app
        .outbox
        .iter()
        .filter_map(|c| match c {
            Command::Deck(1, DeckCommand::Nudge(s)) => Some(*s),
            _ => None,
        })
        .collect();
    assert_eq!(nudges.len(), 1, "{:?}", h.app.outbox);
    assert!((nudges[0] - 0.004).abs() < 1e-9, "{nudges:?}");
}

#[test]
fn a_fast_search_adds_up_the_turns_read_in_one_frame() {
    use fades_engine::{Command, DeckCommand};
    let mut h = Harness::new("jog-search");
    let mut state = h.app.engine_state();
    state.decks[1].position_s = 30.0;
    h.app.outbox.clear();
    for _ in 0..3 {
        h.app
            .execute(Action::JogSearch { deck: 1 }, Trigger::Delta(0.25), &state);
    }
    let seeks: Vec<f64> = h
        .app
        .outbox
        .iter()
        .filter_map(|c| match c {
            Command::Deck(1, DeckCommand::Seek { seconds }) => Some(*seconds),
            _ => None,
        })
        .collect();
    assert_eq!(seeks, [50.0, 70.0, 90.0], "80 s a turn");
    assert!(
        !h.app
            .outbox
            .iter()
            .any(|c| matches!(c, Command::Deck(_, DeckCommand::JogStart))),
        "nothing held: no scratch"
    );
    // The top touched: the deck is taken again where the search lands.
    h.app
        .execute(Action::JogTouch { deck: 1 }, Trigger::Press, &state);
    h.app.outbox.clear();
    h.app
        .execute(Action::JogSearch { deck: 1 }, Trigger::Delta(0.25), &state);
    assert!(matches!(
        h.app.outbox[..],
        [
            Command::Deck(1, DeckCommand::Seek { .. }),
            Command::Deck(1, DeckCommand::JogStart)
        ]
    ));
}

#[test]
fn link_on_is_kept_with_the_session() {
    let mut h = Harness::new("link-status");
    let state = h.app.engine_state();
    let status = h.app.current_status(&state);
    assert!(!status.link, "off by default");
    let mut next = Harness::new("link-status-next");
    next.app.settings.status = status;
    next.app.restore_status();
    assert!(!next.app.link.enabled(), "a session saved with Link off");
}

#[test]
fn seek_moves_the_playhead_to_a_share_of_the_track() {
    use fades_engine::{Command, DeckCommand};
    let mut h = Harness::new("seek");
    let mut state = h.app.engine_state();
    state.decks[1].duration_s = 120.0;
    h.app.outbox.clear();
    h.app
        .execute(Action::Seek { deck: 1 }, Trigger::Set(0.25), &state);
    assert!(h.app.outbox.iter().any(|c| matches!(
        c,
        Command::Deck(1, DeckCommand::Seek { seconds }) if (*seconds - 30.0).abs() < 1e-9
    )));
}

#[test]
fn a_new_session_starts_as_the_last_one_ended() {
    use fades_engine::{Command, DeckCommand, SyncCommand};

    let mut h = Harness::new("session");
    let state = h.app.engine_state();
    h.app
        .execute(Action::Volume { channel: 1 }, Trigger::Set(0.3), &state);
    h.app.execute(Action::Crossfader, Trigger::Set(0.8), &state);
    h.app.outbox.extend([
        Command::Deck(0, DeckCommand::SetTempo(1.05)),
        Command::Deck(1, DeckCommand::SetKeylock(false)),
        Command::Sync(SyncCommand::SetSync(1, true)),
        Command::Sync(SyncCommand::SetClockBpm(128.0)),
    ]);
    h.frame();
    h.frame();
    let state = h.app.engine_state();
    let status = h.app.current_status(&state);
    assert!((status.decks[0].tempo - 1.05).abs() < 1e-9);
    assert!(status.decks[1].synced);
    assert!((status.clock_bpm - 128.0).abs() < 1e-9);

    let mut next = Harness::new("session-next");
    next.app.settings.status = status.clone();
    next.app.restore_status();
    next.frame();
    next.frame();
    let state = next.app.engine_state();
    let mut synced = status.clone();
    for deck in &mut synced.decks {
        deck.synced = true;
        deck.keylock = true;
    }
    assert_eq!(next.app.current_status(&state), synced);
    assert!((state.mixer.channels[1].fader - 0.3).abs() < 1e-6);
    assert!(
        state.sync.synced[0] && state.sync.synced[1],
        "every deck starts synced"
    );
    assert!(
        state.decks[..status.decks.len()].iter().all(|d| d.keylock),
        "and with keylock on"
    );
    for d in &state.decks {
        assert!(!d.loaded, "no track comes back");
    }
}

#[test]
fn keylock_is_on_by_default() {
    let mut h = Harness::new("keylock");
    h.frame();
    h.frame();
    let state = h.app.engine_state();
    let players = &state.decks[..fades_engine::DECKS];
    assert!(players.iter().all(|d| d.keylock), "the player decks");
}

#[test]
fn the_keylock_quality_setting_reaches_the_decks() {
    let mut h = Harness::new("keylock-quality");
    h.frame();
    h.frame();
    let engines = |h: &mut Harness| h.app.engine_state().decks.map(|d| d.keylock_engine);
    assert_eq!(
        engines(&mut h),
        [KeylockEngine::Light; SLOTS],
        "Light by default"
    );
    // The Performance page and the Preferences row set the one choice; the
    // decks follow on the next frames, with no other call.
    h.app.settings.limits.keylock =
        fades_capability::Choice::Manual(fades_capability::KeylockQuality::Fine);
    h.frame();
    h.frame();
    assert_eq!(engines(&mut h), [KeylockEngine::Fine; SLOTS]);
    h.app.settings.limits.keylock = fades_capability::Choice::Auto;
    h.frame();
    h.frame();
    assert_eq!(
        engines(&mut h),
        [KeylockEngine::Light; SLOTS],
        "Auto, never tested: Light"
    );
}

#[test]
fn the_auto_master_setting_reaches_the_engine() {
    let mut h = Harness::new("auto-master");
    h.frame();
    assert!(h.app.engine_state().sync.auto, "on by default");
    h.app.settings.auto_master = false;
    h.app.send_deck_settings();
    h.frame();
    h.frame();
    assert!(!h.app.engine_state().sync.auto);
}

#[test]
fn a_controller_cuts_an_eq_band_and_brings_it_back() {
    let mut h = Harness::new("eq-kill");
    let state = h.app.engine_state();
    let kill = Action::EqKill {
        channel: 1,
        band: 2,
    };
    let level = state.mixer.channels[1].eq[2];
    h.app.execute(kill, Trigger::Press, &state);
    h.frame();
    h.frame();
    assert!(h.app.mixer.knobs().kill[1][2]);
    assert_eq!(h.app.engine_state().mixer.channels[1].eq[2], 0.0);
    let state = h.app.engine_state();
    h.app.execute(kill, Trigger::Press, &state);
    h.frame();
    h.frame();
    assert!(!h.app.mixer.knobs().kill[1][2]);
    assert!((h.app.engine_state().mixer.channels[1].eq[2] - level).abs() < 1e-6);
}

#[test]
fn a_controller_filter_knob_switches_the_filter_on_and_off_at_the_middle() {
    let mut h = Harness::new("filter-switch");
    let filter = Action::Filter { channel: 1 };
    let state = h.app.engine_state();
    h.app.execute(filter, Trigger::Set(0.9), &state);
    h.app.flush();
    h.until_engine("the filter reaches the engine", |s| {
        (s.mixer.channels[1].filter - 0.8).abs() < 1e-6
    });
    assert!(h.app.mixer.status().filter_on[1], "turned away: on");
    let state = h.app.engine_state();
    h.app.execute(filter, Trigger::Set(64.0 / 127.0), &state);
    h.app.flush();
    h.until_engine("the filter is off in the engine", |s| {
        s.mixer.channels[1].filter.abs() < 1e-6
    });
    assert!(
        !h.app.mixer.status().filter_on[1],
        "back in the middle: off"
    );
}

#[test]
fn reset_puts_mixer_controls_back_to_their_default() {
    let mut h = Harness::new("reset");
    let state = h.app.engine_state();
    let start = h.app.mixer.knobs();
    h.app
        .execute(Action::Volume { channel: 1 }, Trigger::Set(0.3), &state);
    h.app.execute(Action::Crossfader, Trigger::Set(0.9), &state);
    h.app
        .execute(Action::Volume { channel: 1 }, Trigger::Reset, &state);
    h.app.execute(Action::Crossfader, Trigger::Reset, &state);
    let k = h.app.mixer.knobs();
    assert!((k.fader[1] - start.fader[1]).abs() < 1e-6);
    assert!((k.crossfader - start.crossfader).abs() < 1e-6);
    let gain = Action::Gain { channel: 2 };
    h.app.execute(gain, Trigger::Delta(2.0), &state);
    let turned = h.app.mixer.knobs().gain[2] - start.gain[2];
    assert!(
        (turned - 2.0 * fades_control::RELATIVE_STEP).abs() < 1e-6,
        "two encoder steps up: {turned}"
    );
    h.app.execute(gain, Trigger::Set(1.0), &state);
    h.app.execute(gain, Trigger::Reset, &state);
    let db = crate::mixer_view::gain_db(h.app.mixer.knobs().gain[2]);
    assert!(db.abs() < 1e-4, "a gain reset is unity, not {db} dB");
    h.app
        .execute(Action::PlayPause { deck: 0 }, Trigger::Reset, &state);
    h.app
        .execute(Action::Tempo { deck: 0 }, Trigger::Set(0.9), &state);
    h.app
        .execute(Action::Tempo { deck: 0 }, Trigger::Reset, &state);
    assert_eq!(h.app.decks[0].tempo_fader_position(), 0.0);
}

#[test]
fn a_saved_fx_assignment_reaches_the_engine_and_one_press_switches_it() {
    let mut h = Harness::new("fx-assign");
    h.frame();
    h.frame();
    assert!(h.app.engine_state().fx.assign[0][0], "A starts on unit 1");
    // Saved: only C on unit 1.
    let mut saved = serde_json::to_value(h.app.fx.status()).unwrap();
    for (u, unit) in saved.as_array_mut().unwrap().iter_mut().enumerate() {
        unit["controls"]["assign"] = serde_json::json!([false, false, u == 0, false]);
    }
    h.app.settings.status.fx = Some(serde_json::from_value(saved).unwrap());
    h.app.restore_status();
    h.frame();
    h.frame();
    let engine = |h: &mut Harness| h.app.engine_state().fx.assign;
    assert!(!engine(&mut h)[0][0], "the saved assignment, off included");
    assert!(engine(&mut h)[2][0]);
    let press = |h: &mut Harness| {
        let state = h.app.engine_state();
        let assign = Action::FxAssign {
            channel: 0,
            unit: 0,
        };
        h.app.execute(assign, Trigger::Press, &state);
        h.frame();
        h.frame();
        engine(h)[0][0]
    };
    assert!(press(&mut h), "one press assigns");
    assert!(!press(&mut h), "the next one takes it off");
}

#[test]
fn the_deck_count_and_stem_levels_reach_the_controllers() {
    let mut h = Harness::new("stem-knobs");
    h.app.controls = Some(crate::controls::Controls::detached());
    h.app.settings.deck_count = 2;
    h.app.decks[0].stem_controls[3].volume = 0.4;
    h.frame();
    let shown = *h.app.controls.as_ref().unwrap().shown();
    assert_eq!(shown.deck_count, 2);
    assert!(
        (shown.stem_levels[0][3] - 0.4).abs() < f32::EPSILON,
        "the lane's level, as the stem knobs compare it"
    );
    h.app.settings.deck_count = 4;
    h.frame();
    assert_eq!(h.app.controls.as_ref().unwrap().shown().deck_count, 4);
}

#[test]
fn a_strip_switched_to_stem_reaches_the_controllers() {
    let mut h = Harness::new("stem-switch");
    h.app.controls = Some(crate::controls::Controls::detached());
    h.frame();
    assert_eq!(
        h.app.controls.as_ref().unwrap().shown().stem_switch,
        [false; 4]
    );
    h.app.mixer.show_stem_levels(1, false);
    h.frame();
    assert_eq!(
        h.app.controls.as_ref().unwrap().shown().stem_switch,
        [false, true, false, false],
        "the knobs of channel B set stems"
    );
}

#[test]
fn tempo_reset_brings_the_fader_back_to_the_middle() {
    let mut h = Harness::new("tempo-reset");
    let state = h.app.engine_state();
    let nudge = |h: &mut Harness, steps| {
        h.app.execute(
            Action::TempoRelative { deck: 0 },
            Trigger::Delta(steps),
            &state,
        );
        h.app.decks[0].tempo_fader_position()
    };
    assert!((nudge(&mut h, 30.0) - 0.3).abs() < 1e-4);
    h.app
        .execute(Action::TempoReset { deck: 0 }, Trigger::Press, &state);
    assert!(h.app.decks[0].tempo_fader_position().abs() < 1e-5);
    assert!(
        (nudge(&mut h, 1.0) - 0.01).abs() < 1e-4,
        "the next move starts from the middle, not from the old tempo"
    );
}

#[test]
fn focus_actions_move_the_focus_and_the_deck_marks_follow() {
    let mut h = Harness::new("focus");
    let state = h.app.engine_state();
    assert_eq!(h.app.focus.deck, 0, "deck A at start-up");
    h.app
        .execute(Action::DeckFocus { deck: 2 }, Trigger::Press, &state);
    h.app.execute(Action::FocusToggle, Trigger::Press, &state);
    assert_eq!(h.app.focus.deck, 0);
    h.app.execute(Action::FocusToggle, Trigger::Press, &state);
    assert_eq!(h.app.focus.deck, 2);
    h.frame();
    assert!(h.app.decks[2].standing.focused && !h.app.decks[0].standing.focused);
}

#[test]
fn changing_the_audio_device_keeps_the_decks() {
    let mut h = Harness::new("audio-change");
    h.app.decks[0].pending.open = Some(PathBuf::from("kept.wav"));
    h.app.change_audio();
    assert_eq!(
        h.app.decks[0].pending.open,
        Some(PathBuf::from("kept.wav")),
        "same rate: the stream moves, the decks stay"
    );
}

#[test]
fn pad_pages_fader_start_and_tempo_range() {
    use fades_engine::{Command, DeckCommand};
    let mut h = Harness::new("rbpads");
    let mut state = h.app.engine_state();
    state.decks[0].duration_s = 100.0;
    let key = |app: &App, want: f32| {
        app.outbox.iter().any(
            |c| matches!(c, Command::Deck(0, DeckCommand::SetKeyAdjust(k)) if (k - want).abs() < 1e-6),
        )
    };
    let toggled = |app: &App| {
        app.outbox
            .iter()
            .any(|c| matches!(c, Command::Deck(0, DeckCommand::TogglePlay)))
    };
    h.app.outbox.clear();
    h.app.execute(
        Action::KeyShiftPad { deck: 0, pad: 0 },
        Trigger::Press,
        &state,
    );
    assert!(key(&h.app, 4.0));
    h.app.execute(
        Action::KeyShiftPage {
            deck: 0,
            direction: -1.0,
        },
        Trigger::Press,
        &state,
    );
    h.app.outbox.clear();
    h.app.execute(
        Action::KeyShiftPad { deck: 0, pad: 0 },
        Trigger::Press,
        &state,
    );
    assert!(key(&h.app, 12.0));
    h.app.outbox.clear();
    let start = Action::FaderStart {
        deck: 0,
        play: true,
    };
    h.app.execute(start, Trigger::Press, &state);
    assert!(toggled(&h.app));
    state.decks[0].playing = true;
    h.app.outbox.clear();
    h.app.execute(start, Trigger::Press, &state);
    assert!(!toggled(&h.app));
    state.decks[0].tempo = 1.0;
    h.app
        .execute(Action::TempoRangeCycle { deck: 0 }, Trigger::Press, &state);
    assert!((h.app.decks[0].tempo_range() - 0.10).abs() < 1e-6);
}

#[test]
fn keyboard_pads_pick_a_hot_cue_then_play_it_at_a_key() {
    use fades_engine::{Command, CueKind, DeckCommand, HotcuePoint};
    let mut h = Harness::new("rbkeys");
    let mut state = h.app.engine_state();
    state.decks[0].duration_s = 100.0;
    state.decks[0].hotcues[2] = Some(HotcuePoint {
        start_s: 10.0,
        kind: CueKind::Cue,
        loop_s: None,
    });
    let pad = |pad| Action::KeyboardPad { deck: 0, pad };
    assert_eq!(
        h.app.pad_layer_action(pad(0), Trigger::Press, &state),
        Some((Action::Hotcue { deck: 0, slot: 0 }, Trigger::Press))
    );
    assert_eq!(h.app.pad_layer_action(pad(2), Trigger::Press, &state), None);
    h.app.outbox.clear();
    assert_eq!(
        h.app.pad_layer_action(pad(0), Trigger::Press, &state),
        Some((Action::Hotcue { deck: 0, slot: 2 }, Trigger::Press))
    );
    assert!(h.app.outbox.iter().any(
        |c| matches!(c, Command::Deck(0, DeckCommand::SetKeyAdjust(k)) if (k - 4.0).abs() < 1e-6)
    ));
    assert_eq!(
        h.app
            .pad_layer_action(Action::KeyboardDelete { deck: 0 }, Trigger::Press, &state),
        Some((Action::DeleteHotcue { deck: 0, slot: 2 }, Trigger::Press))
    );
    assert_eq!(h.app.pad_pages[0].key_cue, None);
}

#[test]
fn a_sample_deck_loads_a_cell_plays_it_and_saves_its_set() {
    use crate::sample_view::DeckKind;
    use fades_engine::{CellState, PlayerState};

    let mut h = Harness::new("sample_deck");
    let id = h.tracks(&["Kick"])[0];
    h.app.set_deck_kind(0, DeckKind::SampleDeck);
    h.app.flush();
    h.until_engine("deck A is a sample deck", |s| s.sample_deck[0].is_some());
    assert_eq!(h.app.deck_kind(0), DeckKind::SampleDeck);
    h.app.load_cell(0, 1, 2, id);
    h.until_engine("the cell holds the sample", |s| {
        s.sample_deck[0].is_some_and(|r| r.slots[1].cells[2] == CellState::Loaded)
    });
    let view = h.app.decks[0].sample_deck.as_ref().unwrap();
    assert_eq!(view.cell(1, 2).unwrap().name, "Kick");
    assert_eq!(
        view.cell(1, 2).unwrap().play_type,
        1,
        "no sample type: one-shot"
    );
    assert!(view.modified);
    let out = &mut h.app.outbox;
    h.app.decks[0].sample_deck.as_mut().unwrap().set.quant_on = false;
    h.app.decks[0]
        .sample_deck
        .as_mut()
        .unwrap()
        .trigger(1, 2, true, out);
    let _ = out;
    h.app.flush();
    h.until_engine("the slot plays", |s| {
        s.sample_deck[0].is_some_and(|r| r.slots[1].player == PlayerState::Playing)
    });
    h.app.save_sample_set(0, false);
    let sets = h.app.browser.library_sets();
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0].set.title, "New Sample Set");
    assert_eq!(sets[0].track_of(1, 2), Some(id));
    let view = h.app.decks[0].sample_deck.as_ref().unwrap();
    assert_eq!(view.set_id, Some(sets[0].id));
    assert!(!view.modified);
    h.app.set_deck_kind(0, DeckKind::Track);
    h.app.flush();
    h.until_engine("deck A is a track deck again", |s| {
        s.sample_deck[0].is_none()
    });
    assert!(h.app.decks[0].sample_deck.is_none());
}

#[test]
fn a_saved_set_loads_back_with_its_cells() {
    use crate::sample_view::DeckKind;
    use fades_engine::CellState;

    let mut h = Harness::new("sample_deck-set");
    let ids = h.tracks(&["A", "B"]);
    h.app.set_deck_kind(1, DeckKind::SampleDeck);
    h.app.load_cell(1, 0, 0, ids[0]);
    h.app.load_cell(1, 3, 5, ids[1]);
    h.until_engine("both cells load", |s| {
        s.sample_deck[1].is_some_and(|r| {
            r.slots[0].cells[0] == CellState::Loaded && r.slots[3].cells[5] == CellState::Loaded
        })
    });
    h.app.decks[1].sample_deck.as_mut().unwrap().set.title = "Drums".to_owned();
    h.app.save_sample_set(1, false);
    let set = h.app.browser.library_sets()[0].id;
    h.app.set_deck_kind(2, DeckKind::SampleDeck);
    h.app.load_sample_set(2, set);
    h.until_engine("deck C has the set's cells", |s| {
        s.sample_deck[2].is_some_and(|r| {
            r.slots[0].cells[0] == CellState::Loaded && r.slots[3].cells[5] == CellState::Loaded
        })
    });
    let view = h.app.decks[2].sample_deck.as_ref().unwrap();
    assert_eq!(view.set.title, "Drums");
    assert_eq!(view.set_id, Some(set));
    assert_eq!(
        view.tracks[3 * fades_engine::SAMPLE_CELLS + 5],
        Some(ids[1])
    );
    h.app.copy_from_slot(1, 0, 2 * 4 + 3);
    let c = h.app.decks[2].sample_deck.as_mut().unwrap();
    c.set.slots[3].active_cell = 5;
    c.set.slots[3]
        .cells
        .iter_mut()
        .find(|c| c.index == 5)
        .unwrap()
        .reverse = true;
    h.app.copy_from_slot(1, 0, 2 * 4 + 3);
    let b = h.app.decks[1].sample_deck.as_ref().unwrap();
    let copied = b.cell(0, 0).unwrap();
    assert!(copied.reverse, "the source's attributes");
    assert_eq!(b.tracks[0], Some(ids[1]));
    h.app.copy_from_slot(1, 0, 4);
    assert!(
        crate::toast::showing(crate::toast::Kind::Warning, |t| t
            .contains("copied onto itself")),
        "the same slot warns"
    );
    h.app.browser.open_set(set);
    h.press(Action::SampleDeck {
        deck: 3,
        part: fades_control::SamplePart::LoadSet,
    });
    h.until_engine("deck D has the set's cells", |s| {
        s.sample_deck[3].is_some_and(|r| r.slots[3].cells[5] == CellState::Loaded)
    });
}

#[test]
fn a_sample_deck_captures_a_loop_from_a_track_deck() {
    use crate::sample_view::DeckKind;
    use fades_engine::CellState;

    let mut h = Harness::new("sample_deck-capture");
    let id = h.tracks(&["Bass"])[0];
    h.app.load_from_library(0, id);
    h.until_engine("deck A has the track", |s| s.decks[0].loaded);
    h.app.set_deck_kind(1, DeckKind::SampleDeck);
    h.app.flush();
    h.until_engine("deck B is a sample deck", |s| s.sample_deck[1].is_some());
    h.app.decks[1].sample_deck.as_mut().unwrap().capture_source = 0;
    h.app.capture(1, 2, 0);
    h.app.flush();
    h.until_engine("the cell holds the loop", |s| {
        s.sample_deck[1].is_some_and(|r| r.slots[2].cells[0] == CellState::Loaded)
    });
    let view = h.app.decks[1].sample_deck.as_ref().unwrap();
    let cell = view.cell(2, 0).unwrap();
    assert!(cell.name.starts_with("Bass 20"), "{}", cell.name);
    assert_eq!(cell.play_type, 0, "a loop");
    assert!((cell.bpm - 120.0).abs() < 1e-9);
    let beats = h.app.decks[0].loop_beats();
    assert!((view.durations[2 * fades_engine::SAMPLE_CELLS] - beats * 0.5).abs() < 1e-3);
    let sample = view.tracks[2 * fades_engine::SAMPLE_CELLS].unwrap();
    let row = h.app.browser.library_track(sample).unwrap();
    assert!(
        row.path
            .starts_with(h.dir.join("Samples").to_str().unwrap())
    );
    assert!(
        std::path::Path::new(&row.path)
            .extension()
            .is_some_and(|e| e == "wav")
    );
    assert_eq!(row.sample_type, Some(0));
    assert!((row.bpm.unwrap() - 120.0).abs() < 1e-9);
    let lists = h
        .app
        .browser
        .with_lib_value(|lib| {
            let names: Vec<String> = lib
                .playlists_with(sample)?
                .into_iter()
                .filter_map(|id| lib.nodes().ok()?.into_iter().find(|n| n.id == id))
                .map(|n| n.name)
                .collect();
            Ok(names)
        })
        .unwrap();
    assert_eq!(lists, vec![fades_library::playlists::LOOPS.to_owned()]);
    h.app.decks[1].sample_deck.as_mut().unwrap().capture_source = 1;
    h.app.capture(1, 2, 1);
    assert!(
        h.app.decks[1]
            .sample_deck
            .as_ref()
            .unwrap()
            .cell(2, 1)
            .is_none()
    );
    h.app.decks[1].sample_deck.as_mut().unwrap().capture_source = 3;
    h.app.capture(1, 2, 1);
    assert!(
        h.app.decks[1]
            .sample_deck
            .as_ref()
            .unwrap()
            .cell(2, 1)
            .is_none()
    );
}

#[test]
fn cell_modes_and_an_engaged_filter_reach_the_sample_deck() {
    use fades_control::{CellMode, SamplePart, StemPart};

    let mut h = Harness::new("sample_deck-cell-modes");
    let state = h.app.engine_state();
    h.app
        .execute(Action::DeckType { deck: 1 }, Trigger::Delta(1.0), &state);
    h.app.flush();
    h.until_engine("deck B becomes a sample deck", |s| {
        s.sample_deck[1].is_some()
    });
    h.press(Action::SampleDeck {
        deck: 1,
        part: SamplePart::CellTypeModifier,
    });
    let view = h.app.decks[1].sample_deck.as_ref().unwrap();
    assert_eq!(view.cell_mode, CellMode::Type);
    let state = h.app.engine_state();
    h.app.execute(
        Action::Stem {
            deck: 1,
            stem: 2,
            part: StemPart::FilterEngaged,
        },
        Trigger::Set(0.9),
        &state,
    );
    h.app.flush();
    let c = h.app.decks[1].stem_controls[2];
    assert!(c.filter_active() && (c.filter - 0.9).abs() < 1e-6);
}

#[test]
fn mapped_sample_actions_reach_the_deck() {
    use crate::sample_view::DeckKind;
    use fades_control::{SamplePart, SampleSlotPart};
    use fades_engine::CellState;

    let mut h = Harness::new("sample_deck-actions");
    let id = h.tracks(&["Hat"])[0];
    let state = h.app.engine_state();
    h.app
        .execute(Action::DeckType { deck: 1 }, Trigger::Delta(1.0), &state);
    h.app.flush();
    h.until_engine("deck B becomes a sample deck", |s| {
        s.sample_deck[1].is_some()
    });
    assert_eq!(h.app.deck_kind(1), DeckKind::SampleDeck);
    h.app.browser.step_selection(1);
    assert_eq!(h.app.browser.selected(), Some(id));
    h.press(Action::SampleSlot {
        deck: 1,
        slot: 3,
        part: SampleSlotPart::LoadFromList,
    });
    h.until_engine("the cell loads", |s| {
        s.sample_deck[1].is_some_and(|r| r.slots[3].cells[0] == CellState::Loaded)
    });
    h.press(Action::SampleDeck {
        deck: 1,
        part: SamplePart::QuantizeOn,
    });
    assert!(!h.app.decks[1].sample_deck.as_ref().unwrap().set.quant_on);
    h.press(Action::SampleCell {
        deck: 1,
        slot: 3,
        cell: 0,
    });
    h.until_engine("the cell plays", |s| {
        s.sample_deck[1].is_some_and(|r| r.slots[3].cells[0] == CellState::Playing)
    });
    let sample_state = h.app.engine_state().sample_deck[1].unwrap();
    let feedback = h.app.decks[1]
        .sample_deck
        .as_ref()
        .unwrap()
        .feedback(&sample_state, &h.app.decks[1].stem_controls);
    assert_eq!(feedback.slots[3].state, 2);
    assert_eq!(feedback.slots[3].cells[0], 2);
    let state = h.app.engine_state();
    h.app.execute(
        Action::SampleDeck {
            deck: 1,
            part: SamplePart::CellDeleteModifier,
        },
        Trigger::Press,
        &state,
    );
    h.press(Action::SampleCell {
        deck: 1,
        slot: 3,
        cell: 0,
    });
    h.until_engine("the cell is empty", |s| {
        s.sample_deck[1].is_some_and(|r| r.slots[3].cells[0] == CellState::Empty)
    });
}

/// Picks `routing` in live deck `deck`'s panel (what its input list
/// does on a click) and applies it as the frame does after the decks.
fn pick_live_input(h: &mut Harness, deck: usize, routing: Option<(u16, u16)>) {
    h.app.feed_live_views();
    h.app.outbox.clear();
    h.app.decks[deck]
        .live_view
        .as_mut()
        .expect("the live deck's panel")
        .pick(routing);
    h.app.apply_picked_input();
}

#[test]
fn an_input_picked_in_a_live_deck_s_panel_feeds_that_deck() {
    use fades_engine::Command;
    let mut h = Harness::new("live panel input");
    let state = h.app.engine_state();
    h.app.set_live(3, true, &state);
    pick_live_input(&mut h, 3, Some((2, 3)));
    assert_eq!(h.app.settings.input_routing.decks[3], Some((2, 3)));
    assert!(
        h.app
            .outbox
            .iter()
            .any(|c| matches!(c, Command::LiveInput(3, Some((2, 3)))))
    );
    h.app.outbox.clear();
    h.app.apply_picked_input();
    assert!(h.app.outbox.is_empty(), "applied once");
}

#[test]
fn a_single_input_picked_in_a_live_deck_s_panel_plays_on_both_sides_and_is_kept() {
    use fades_engine::Command;
    let mut h = Harness::new("live panel mono");
    let state = h.app.engine_state();
    h.app.set_live(0, true, &state);
    pick_live_input(&mut h, 0, Some((2, 2)));
    assert_eq!(h.app.settings.input_routing.decks[0], Some((2, 2)));
    assert!(
        h.app
            .outbox
            .iter()
            .any(|c| matches!(c, Command::LiveInput(0, Some((2, 2)))))
    );
    h.app.feed_live_views();
    let view = h.app.decks[0].live_view.as_ref().expect("the panel");
    assert_eq!(view.input.routing, Some((2, 2)), "the panel shows it");
    assert!(view.input.peaks.is_empty(), "offline: no inputs");
}

#[test]
fn live_input_needs_a_stopped_deck_and_sends_its_channels() {
    use fades_engine::Command;
    let mut h = Harness::new("live");
    let mut state = h.app.engine_state();
    h.app.settings.input_routing.decks[1] = Some((2, 3));
    state.decks[1].playing = true;
    h.app.set_live(1, true, &state);
    assert!(!h.app.decks[1].live, "playing: refused");
    state.decks[1].playing = false;
    h.app.outbox.clear();
    h.app.set_live(1, true, &state);
    assert!(h.app.decks[1].live);
    assert!(
        h.app
            .outbox
            .iter()
            .any(|c| matches!(c, Command::LiveInput(1, Some((2, 3)))))
    );
    h.app.toggle_live_input(1, &state);
    assert!(!h.app.decks[1].live);
}

#[test]
fn the_deck_type_setting_makes_a_deck_sample_live_input_or_track() {
    use crate::sample_view::DeckKind;
    use crate::status::DeckType;
    let mut h = Harness::new("deck_type");
    let state = h.app.engine_state();
    h.app.set_deck_type(1, DeckType::Sample, &state);
    assert_eq!(h.app.deck_kind(1), DeckKind::SampleDeck);
    h.app.set_deck_type(1, DeckType::LiveInput, &state);
    assert!(h.app.decks[1].live, "Live Input on");
    assert_eq!(
        h.app.deck_kind(1),
        DeckKind::Track,
        "a live deck is a track deck"
    );
    assert_eq!(
        DeckType::of(h.app.deck_kind(1), h.app.decks[1].live),
        DeckType::LiveInput
    );
    h.app.set_deck_type(1, DeckType::Track, &state);
    assert!(!h.app.decks[1].live);
    assert_eq!(h.app.deck_kind(1), DeckKind::Track);
    assert!(!h.app.current_status(&state).decks[1].live);
}

#[test]
fn a_saved_layout_comes_back_with_its_decks_and_leaves_the_fx() {
    use crate::deck_view::DeckSize;
    use crate::layouts::{DeckSetup, ScreenLayout, add};
    use crate::status::DeckType;
    use fades_engine::{FxMode, FxRouting};
    let mut h = Harness::new("layout");
    h.app.settings.fx_routing[0] = FxRouting::Send;
    h.frame();
    let effects = h.app.fx.effects();
    let club = ScreenLayout {
        deck_count: 4,
        deck_sizes: [DeckSize::Micro; fades_engine::DECKS],
        show_fx: false,
        ..ScreenLayout::default()
    };
    let setup = DeckSetup::default();
    add(
        &mut h.app.settings.layouts,
        "Club",
        club.clone(),
        setup.clone(),
    )
    .unwrap();
    assert_eq!(h.app.active_layout(), None);
    let state = h.app.engine_state();
    h.app.set_deck_type(2, DeckType::Sample, &state);
    h.app.set_deck_type(3, DeckType::LiveInput, &state);
    h.app.apply_layout(0);
    h.frame();
    h.frame();
    assert!(h.app.decks.iter().all(|d| d.size() == DeckSize::Micro));
    assert!(
        h.app.decks[2].sample_deck.is_some() && h.app.decks[3].live,
        "a layout leaves the decks' types"
    );
    assert_eq!(
        h.app.fx.modes()[1],
        FxMode::Group,
        "a layout leaves the modes"
    );
    assert_eq!(h.app.fx.effects(), effects);
    assert_eq!(h.app.settings.fx_routing[0], FxRouting::Send);
    assert_eq!(ScreenLayout::of(&h.app.settings), club);
    assert_eq!(h.app.deck_setup(), setup);
    assert_eq!(h.app.active_layout(), Some(0));
}

#[test]
fn the_rebuilt_effects_are_chosen_and_kept_with_the_session() {
    use fades_engine::{Command, EffectKind, FxCommand};
    const FRESH: [EffectKind; 4] = [
        EffectKind::Delay,
        EffectKind::Chorus,
        EffectKind::Reverb,
        EffectKind::SmoothGater,
    ];
    let mut h = Harness::new("fresh-fx");
    h.frame();
    for kind in FRESH {
        assert!(
            h.app.settings.fx_selection.contains(&kind),
            "{kind:?} offered"
        );
    }
    h.app.settings.fx_selection = FRESH.to_vec();
    h.app.fx.selection = FRESH.to_vec();
    let state = h.app.engine_state();
    h.app.outbox.clear();
    // A mapped selector steps from no effect to the one `steps` along.
    for (unit, slot, steps) in [(2, 0, 1.0), (2, 1, 2.0), (2, 2, 3.0), (3, 0, 4.0)] {
        h.app.execute(
            Action::FxSelect { unit, slot },
            Trigger::Delta(steps),
            &state,
        );
    }
    let sent: Vec<(usize, usize, EffectKind)> = h
        .app
        .outbox
        .iter()
        .filter_map(|c| match c {
            Command::Fx(FxCommand::SetEffect {
                unit,
                slot,
                effects,
            }) => Some((*unit, *slot, effects[0].kind())),
            _ => None,
        })
        .collect();
    assert_eq!(
        sent,
        [
            (2, 0, FRESH[0]),
            (2, 1, FRESH[1]),
            (2, 2, FRESH[2]),
            (3, 0, FRESH[3])
        ]
    );
    let effects = h.app.fx.effects();
    assert_eq!(effects[2], [FRESH[0], FRESH[1], FRESH[2]]);
    assert_eq!(effects[3][0], FRESH[3]);
    // The session, written and read back.
    let status = h.app.current_status(&state);
    let text = serde_json::to_string(&status).unwrap();
    let mut next = Harness::new("fresh-fx-next");
    next.app.settings.status = serde_json::from_str(&text).unwrap();
    next.app.restore_status();
    assert_eq!(next.app.fx.effects(), effects);
}

#[test]
fn auto_cue_skips_the_silence_unless_turned_off() {
    let mut h = Harness::new("auto-cue");
    let files = [
        wav_from(&h.dir, "first", None),
        wav_from(&h.dir, "late", Some(22_100)),
    ];
    h.app.browser.add_files(&files);
    h.frame();
    h.app.browser.step_selection(1).unwrap();
    h.press(Action::LoadNext { deck: 0 });
    h.until_engine("deck A is cued at the sound", |s| {
        s.decks[0].loaded && (s.decks[0].cue_s - 0.5).abs() < 1e-6
    });
    assert!((h.app.engine_state().decks[0].position_s - 0.5).abs() < 0.01);
    h.app.settings.auto_cue[1] = false;
    h.frame();
    h.app.browser.step_selection(-1).unwrap();
    h.press(Action::LoadNext { deck: 1 });
    h.until("deck B loads", |app| app.decks[1].track_id().is_some());
    h.until_engine("deck B is loaded", |s| s.decks[1].loaded);
    assert!(h.app.engine_state().decks[1].cue_s.abs() < 1e-9);
}

#[test]
fn background_analysis_writes_the_activity_diary() {
    let mut h = Harness::new("activity");
    let ids = h.tracks(&["Quiet"]);
    h.frame();
    h.app.browser.reanalyse_grid(ids[0], true);
    h.until("the analysis is done", |app| {
        app.browser.activity.entries().count() >= 2
    });
    let texts: Vec<String> = h
        .app
        .browser
        .activity
        .entries()
        .map(|e| e.text.clone())
        .collect();
    assert_eq!(texts[0], "Analysis queued: 1 track");
    assert!(texts[1].starts_with("Analysed: "), "{texts:?}");
}

#[test]
fn a_track_with_replaced_audio_is_analysed_again_and_forgets_its_stems() {
    let mut h = Harness::new("audio-replaced");
    let ids = h.tracks(&["Quiet"]);
    h.frame();
    let lib = h.app.browser.library().unwrap();
    lib.set_stem_hash(ids[0], Some([1, 2, 3, 4])).unwrap();
    let cues = lib.cues(ids[0]).unwrap();
    crate::addon::Host::audio_replaced(&mut *h.app, &ids);
    let lib = h.app.browser.library().unwrap();
    assert_eq!(lib.stem_hash(ids[0]).unwrap(), None);
    assert_eq!(lib.cues(ids[0]).unwrap(), cues);
    h.until("the analysis is done", |app| {
        app.browser.activity.entries().count() >= 2
    });
    let texts: Vec<String> = h
        .app
        .browser
        .activity
        .entries()
        .map(|e| e.text.clone())
        .collect();
    assert_eq!(texts[0], "Analysis queued: 1 track");
    assert!(texts[1].starts_with("Analysed: "), "{texts:?}");
}

#[test]
fn a_failed_audio_engine_asks_for_another_device() {
    let mut h = Harness::new("audio-failure");
    let error = "output device \"Gone\" not found".to_owned();
    h.app.engine = Err(error.clone());
    h.frame();
    assert!(
        h.app.audio_offer.closed_failure.is_none(),
        "the question stays up"
    );
    h.press_key(egui::Key::Escape);
    assert_eq!(h.app.audio_offer.closed_failure.as_deref(), Some(&*error));
}

#[test]
fn advanced_decks_keep_their_panel_in_two_rows() {
    use crate::deck_view::DeckSize;
    let mut h = Harness::new("advanced-rows");
    h.app.settings.deck_count = 4;
    h.frame();
    h.frame();
    let full = h.app.decks[0].min_height();
    h.app.decks[0].set_size(DeckSize::Advanced);
    h.frame();
    h.frame();
    assert!(h.app.decks[0].compact);
    assert!(h.app.decks[0].min_height() > full);
}

#[test]
fn a_zoom_click_on_one_deck_zooms_every_deck_of_that_kind() {
    use crate::deck_view::ZoomKind;
    let mut h = Harness::new("shared-zoom");
    h.app.settings.wave_zoom_s = 4.0;
    h.app.settings.strip_zoom_s = 8.0;
    h.frame();
    h.app.decks[1].zoom(ZoomKind::Deck, 0.5);
    h.app.decks[0].zoom(ZoomKind::Strip, 2.0);
    h.frame();
    assert!((h.app.settings.wave_zoom_s - 2.0).abs() < 1e-9);
    assert!((h.app.settings.strip_zoom_s - 16.0).abs() < 1e-9);
    for deck in &h.app.decks {
        assert!((deck.zoom_of(ZoomKind::Deck) - 2.0).abs() < 1e-9);
        assert!((deck.zoom_of(ZoomKind::Strip) - 16.0).abs() < 1e-9);
    }
}

#[test]
fn deck_parts_shown_or_hidden_reach_the_settings_and_come_back() {
    use crate::deck_view::{BigView, DeckParts, DeckSize, PanelTab};
    let mut h = Harness::new("deck-parts");
    h.big_view_in_decks();
    h.frame();
    h.frame();
    h.app.decks[0].set_size(DeckSize::Full);
    h.frame();
    h.frame();
    let full = h.app.decks[0].min_height();
    let parts = h.app.decks[0].parts().with_big_view(BigView::Off);
    h.app.decks[0].set_parts(parts);
    h.frame();
    h.frame();
    assert_eq!(h.app.settings.deck_parts[0], parts, "saved like the size");
    assert_eq!(
        h.app.settings.deck_parts[1], parts,
        "deck B shares A's layout"
    );
    assert_eq!(h.app.decks[1].parts(), parts);
    assert_eq!(
        h.app.settings.deck_parts[2].big_view,
        BigView::StemLanes,
        "row C/D keeps its own big view"
    );
    assert!(
        h.app.decks[0].min_height() < full,
        "without the big waveform the deck needs less room"
    );

    // A size picked on D reaches C, not A or B.
    h.app.decks[3].set_size(DeckSize::Essential);
    h.frame();
    assert_eq!(h.app.decks[2].size(), DeckSize::Essential);
    assert_eq!(h.app.decks[0].size(), DeckSize::Full);
    // The big view's look and position from D reach C, not A or B.
    let shown = parts.with_big_view(BigView::Waveform);
    let above = shown.with_position(crate::deck_view::WaveAbove::Big);
    h.app.decks[3].set_layout(DeckSize::Full, above);
    h.frame();
    assert_eq!(h.app.decks[0].parts(), parts, "A keeps its own");
    for (d, deck) in h.app.decks.iter().enumerate().skip(2) {
        assert_eq!(
            (deck.size(), deck.parts()),
            (DeckSize::Full, above),
            "deck {d}"
        );
    }
    assert_eq!(
        h.app.decks[2].parallel_strip(),
        Some(91.0),
        "nothing loaded: the strip above keeps its room all the same"
    );
    h.app.decks[2].set_parts(parts);
    h.frame();
    for deck in &h.app.decks {
        assert_eq!(deck.parallel_strip(), None, "hidden: no strip above");
    }

    // A restart takes the saved parts back, with the panel that was open.
    h.app.settings.deck_sizes[0] = DeckSize::Advanced;
    h.app.settings.deck_parts[0] = DeckParts {
        panel: PanelTab::Grid,
        ..parts
    };
    h.app.decks = std::array::from_fn(crate::deck_view::DeckView::new);
    h.app.restore_deck_layouts();
    for deck in [0, 1] {
        assert_eq!(h.app.decks[deck].panel, Some(PanelTab::Grid));
        assert_eq!(h.app.decks[deck].parts().panel, PanelTab::Grid);
    }
}

#[test]
fn deck_layouts_saved_one_per_deck_read_as_their_row_s_first_deck() {
    use crate::deck_view::{BigView, DeckSize};
    use BigView::{Off, Waveform};
    use DeckSize::{Advanced, Essential};
    let mut h = Harness::new("deck-rows-old");
    let text = r#"{
        "deck_sizes": ["Advanced", "Micro", "Essential", "Full"],
        "deck_parts": [
            {"close_up": true, "stem_lanes": false},
            {"overview": false},
            {"close_up": false, "stem_lanes": false, "hotcue_pads": true, "loop_controls": false},
            {}
        ]
    }"#;
    let (settings, rejected) = crate::prefs::Settings::from_json(text);
    assert_eq!(rejected, Vec::<String>::new());
    h.app.settings = settings;
    h.app.restore_deck_layouts();
    h.frame();
    let sizes: Vec<DeckSize> = h
        .app
        .decks
        .iter()
        .map(crate::deck_view::DeckView::size)
        .collect();
    assert_eq!(sizes, [Advanced, Advanced, Essential, Essential]);
    let views: Vec<BigView> = h.app.decks.iter().map(|d| d.parts().big_view).collect();
    assert_eq!(
        views,
        [Waveform, Waveform, Off, Off],
        "the old switches map, each row's first deck's for its row"
    );
    let saved: Vec<BigView> = h
        .app
        .settings
        .deck_parts
        .iter()
        .map(|p| p.big_view)
        .collect();
    assert_eq!(saved, views);
    assert_eq!(h.app.settings.deck_sizes, sizes[..]);
}

#[test]
fn a_hidden_readout_is_saved_for_the_row_and_read_back() {
    use crate::deck_view::Readout;
    let mut h = Harness::new("readouts");
    h.frame();
    let parts = h.app.decks[1]
        .parts()
        .with_readout(Readout::Pitch, false)
        .with_readout(Readout::TimeElapsed, true);
    h.app.decks[1].set_parts(parts);
    h.frame();
    h.frame();
    for deck in [0, 1] {
        let readouts = h.app.settings.deck_parts[deck].readouts;
        assert!(!readouts.shows(Readout::Pitch), "deck {deck}");
        assert!(readouts.shows(Readout::TimeElapsed), "deck {deck}");
    }
    assert!(h.app.settings.deck_parts[2].readouts.shows(Readout::Pitch));
    let text = serde_json::to_string(&h.app.settings).unwrap();
    let (back, rejected) = crate::prefs::Settings::from_json(&text);
    assert_eq!(rejected, Vec::<String>::new());
    assert_eq!(back.deck_parts, h.app.settings.deck_parts);
}

#[test]
fn stem_lanes_above_the_decks_fit_in_the_waveform_s_strip() {
    use crate::deck_view::{BigView, DeckParts, DeckSize, WaveAbove};
    let mut h = Harness::new("stems-above");
    let Some(file) = factory_stem_copy(&h.dir) else {
        return;
    };
    let above = |wave| {
        DeckParts::default()
            .with_big_view(BigView::StemLanes)
            .with_position(wave)
    };
    h.app.decks[0].set_layout(DeckSize::Full, above(WaveAbove::Big));
    let id = h.app.browser.add_files(&[file])[0];
    h.app.load_from_library(0, id);
    h.until_engine("deck A plays stems", |s| s.decks[0].stems);
    h.until("deck A shows its lanes", |app| {
        app.decks[0].shape().big_above() == BigView::StemLanes && app.decks[0].lanes_ready()
    });
    assert_eq!(
        h.app.decks[0].parallel_strip(),
        Some(91.0),
        "the lanes take the waveform's strip"
    );
    h.app.decks[0].set_parts(above(WaveAbove::Small));
    h.frame();
    assert_eq!(
        h.app.decks[0].parallel_strip(),
        Some(35.0),
        "the small strip shows the waveform"
    );
    h.app.decks[0].set_parts(above(WaveAbove::Big).with_big_view(BigView::Waveform));
    h.frame();
    assert_eq!(h.app.decks[1].parallel_strip(), Some(91.0), "B follows A");
}

#[test]
fn the_deck_menu_changes_the_shared_layout_settings() {
    use crate::deck_view::{DeckEvent, LayoutEdit};
    use crate::status::DeckType;
    use crate::waveform::WaveMode;
    let mut h = Harness::new("deck-menu");
    h.frame();
    let edits = [
        LayoutEdit::WaveMode(WaveMode::Stems),
        LayoutEdit::DeckCount(4),
        LayoutEdit::DeckType {
            deck: 1,
            deck_type: DeckType::Sample,
        },
    ];
    h.app
        .handle_deck_events(edits.map(DeckEvent::Layout).into_iter().collect());
    h.frame();
    h.frame();
    assert_eq!(h.app.settings.wave_mode, WaveMode::Stems);
    assert_eq!(
        crate::waveform::WaveStyle::get(&h.ctx).mode,
        WaveMode::Stems,
        "the decks draw with it"
    );
    assert_eq!(h.app.settings.deck_count, 4);
    assert!(h.app.decks[1].sample_deck.is_some(), "deck B plays samples");
    assert!(h.app.decks.iter().all(|d| d.deck_count == 4));
}

#[test]
fn each_row_keeps_its_own_big_view_and_the_overviews_share_their_mode() {
    use crate::deck_view::{BigView, DeckEvent, DeckParts, DeckSize, LayoutEdit, WaveAbove};
    use crate::waveform::{WaveMode, WaveStyle};
    let mut h = Harness::new("row-big-view");
    h.frame();
    let before = h.app.decks[0].parts();
    h.app.decks[2].set_layout(
        DeckSize::Full,
        DeckParts::default()
            .with_big_view(BigView::Off)
            .with_position(WaveAbove::Small),
    );
    h.frame();
    for d in [2, 3] {
        let deck = &h.app.decks[d];
        assert_eq!(deck.size(), DeckSize::Full, "deck {d}");
        assert_eq!(deck.parts().position, WaveAbove::Small, "deck {d}");
        assert_eq!(deck.parts().big_view, BigView::Off, "deck {d}");
    }
    for d in [0, 1] {
        assert_eq!(h.app.decks[d].parts(), before, "row A/B keeps its own");
    }
    let kept = h.app.settings.deck_parts.map(|p| p.big_view);
    assert_eq!(kept[2..], [BigView::Off; 2], "kept for row C/D");
    assert_eq!(kept[..2], [before.big_view; 2], "and row A/B's for A/B");
    let edit = LayoutEdit::OverviewMode(WaveMode::FullSpectrogram);
    h.app.handle_deck_events(vec![DeckEvent::Layout(edit)]);
    h.frame();
    h.frame();
    assert_eq!(h.app.settings.overview_wave_mode, WaveMode::FullSpectrogram);
    assert_eq!(
        WaveStyle::overview(&h.ctx).mode,
        WaveMode::FullSpectrogram,
        "the overviews draw with it"
    );
    assert_ne!(WaveStyle::get(&h.ctx).mode, WaveMode::FullSpectrogram);
}

fn click_wav(dir: &Path, name: &str, bpm: u32, seconds: u32) -> PathBuf {
    let frames = (RATE * seconds) as usize;
    let period = (RATE * 60 / bpm) as usize;
    let mut samples = vec![0i16; frames * 2];
    for beat in (0..frames.saturating_sub(400)).step_by(period) {
        for i in 0..400 {
            let v = if i % 2 == 0 { 20_000 } else { -20_000 };
            samples[2 * (beat + i)..2 * (beat + i) + 2].fill(v);
        }
    }
    write_wav(dir, name, &samples)
}

#[test]
fn the_grid_panel_keeps_the_grid_found_when_an_unanalysed_track_loads() {
    use crate::deck_view::{DeckSize, PanelTab};
    let mut h = Harness::new("grid-panel-load");
    let file = click_wav(&h.dir, "clicks", 120, 12);
    let id = h.app.browser.add_files(std::slice::from_ref(&file))[0];
    let tag_tempo = fades_library::AnalysisUpdate {
        bpm: Some(120.0),
        ..Default::default()
    };
    h.app
        .browser
        .library()
        .unwrap()
        .save_analysis(id, &tag_tempo)
        .unwrap();
    h.app.settings.auto_analyze_on_load = true;
    h.app.decks[0].set_size(DeckSize::Advanced);
    h.app.decks[0].panel = Some(PanelTab::Grid);
    h.frame();
    h.app.load_from_library(0, id);
    h.until("deck A tells it is analysing", |app| {
        app.decks[0].is_analysing()
    });
    h.until_engine("the analysis sets the grid", |s| s.decks[0].grid.is_some());
    h.until("deck A is done analysing", |app| {
        !app.decks[0].is_analysing()
    });
    for _ in 0..10 {
        h.frame();
    }
    let bpm = h.grid(0).map(|g| g.bpm());
    assert!(bpm.is_some_and(|b| (b - 120.0).abs() < 0.5), "{bpm:?}");
    let row = h.app.browser.library().unwrap().track(id).unwrap().unwrap();
    assert!(
        row.bpm.is_some_and(|b| (b - 120.0).abs() < 0.5),
        "{:?}",
        row.bpm
    );
}

#[test]
fn the_test_wavs_decode_with_their_length_and_rate() {
    let h = Harness::new("test-wavs");
    for (file, seconds) in [
        (silent_wav(&h.dir, "silent"), 1.0),
        (wav_from(&h.dir, "late", Some(22_050)), 1.0),
        (click_wav(&h.dir, "clicks", 120, 3), 3.0),
    ] {
        let track = fades_decode::decode_file(&file).unwrap();
        assert_eq!(track.sample_rate(), 44_100, "{}", file.display());
        assert!(
            (track.duration_s() - seconds).abs() < 1e-3,
            "{}: {}",
            file.display(),
            track.duration_s()
        );
        let peak = |from: usize, to: usize| {
            track.samples()[from..to]
                .iter()
                .fold(0.0f32, |m, s| m.max(s.abs()))
        };
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        match name.as_str() {
            "silent" => assert!(peak(0, track.samples().len()) < 1e-6),
            "late" => {
                assert!(peak(0, 2 * 22_050) < 1e-6, "silent before the sound");
                assert!(peak(2 * 22_050, track.samples().len()) > 0.2);
            }
            _ => {
                assert!(peak(0, 800) > 0.5, "a click on the first beat");
                assert!(peak(2 * 1_000, 2 * 22_000) < 1e-6, "quiet between beats");
                assert!(peak(2 * 22_050, 2 * 22_050 + 800) > 0.5, "the next beat");
            }
        }
    }
}

fn analysed_track(h: &mut Harness, name: &str, complete: bool) -> i64 {
    let file = click_wav(&h.dir, name, 120, 6);
    let id = h.app.browser.add_files(std::slice::from_ref(&file))[0];
    let update = fades_library::AnalysisUpdate {
        bpm: Some(120.0),
        grid_anchor_s: complete.then_some(0.0),
        musical_key: complete.then_some(0),
        key_text: complete.then(|| "1d".to_owned()),
        lufs: complete.then_some(-9.0),
        ..Default::default()
    };
    h.app
        .browser
        .library()
        .unwrap()
        .save_analysis(id, &update)
        .unwrap();
    id
}

#[test]
fn a_fully_analysed_track_loads_without_analysing() {
    let mut h = Harness::new("load-complete");
    h.app.settings.auto_analyze_on_load = true;
    let id = analysed_track(&mut h, "done", true);
    h.frame();
    h.app.load_from_library(0, id);
    h.until("deck A is free", |app| {
        app.decks[0].track_id() == Some(id) && !app.decks[0].is_busy()
    });
    assert!(!h.app.decks[0].is_analysing());
    h.until_grid(0, "the stored grid is set", |_| true);
    let grid = h.grid(0);
    assert_eq!(grid.map(|g| (g.bpm(), g.anchor_s())), Some((120.0, 0.0)));
}

#[test]
fn a_track_plays_while_it_decodes_and_ends_up_whole_on_the_deck() {
    let mut h = Harness::new("load-growing");
    h.app.settings.auto_analyze_on_load = false;
    let file = click_wav(&h.dir, "growing", 120, 6);
    let id = h.app.browser.add_files(std::slice::from_ref(&file))[0];
    h.frame();
    h.app.load_from_library(0, id);
    h.until_engine("deck A is loaded", |s| s.decks[0].loaded);
    h.until("deck A is free", |app| !app.decks[0].is_busy());
    let (audio, _) = h.app.decks[0].audio().expect("the whole track");
    assert_eq!(*audio, fades_decode::decode_file(&file).unwrap());
    let state = h.app.engine_state().decks[0];
    assert!((state.duration_s - audio.duration_s()).abs() < 1e-9);
    assert!(!state.stems);
}

#[test]
fn an_unanalysed_track_frees_the_deck_when_analysis_on_load_is_off() {
    let mut h = Harness::new("load-no-analysis");
    h.app.settings.auto_analyze_on_load = false;
    let id = analysed_track(&mut h, "raw", false);
    h.frame();
    h.app.load_from_library(0, id);
    h.until_engine("deck A is loaded", |s| s.decks[0].loaded);
    assert!(!h.app.decks[0].is_analysing());
    h.until("deck A is free", |app| !app.decks[0].is_busy());
    assert_eq!(h.app.engine_state().decks[0].grid, None);
}

/// A track with its analysis done at this tempo, so loading it does not analyse.
fn tempo_track(h: &mut Harness, name: &str, bpm: f64) -> i64 {
    let file = click_wav(&h.dir, name, 120, 2);
    let id = h.app.browser.add_files(std::slice::from_ref(&file))[0];
    let update = fades_library::AnalysisUpdate {
        bpm: Some(bpm),
        grid_anchor_s: Some(0.0),
        musical_key: Some(0),
        key_text: Some("1d".to_owned()),
        lufs: Some(-9.0),
        ..Default::default()
    };
    let lib = h.app.browser.library().unwrap();
    lib.save_analysis(id, &update).unwrap();
    id
}

#[test]
fn a_smartlist_follows_the_tempo_master_deck() {
    let mut h = Harness::new("follow-master");
    h.app.settings.auto_analyze_on_load = false;
    let slow = tempo_track(&mut h, "slow", 120.0);
    let fast = tempo_track(&mut h, "fast", 140.0);
    let list = h
        .app
        .browser
        .library()
        .unwrap()
        .create_node(
            None,
            fades_library::NodeKind::Smartlist,
            "Fits",
            Some("$BPM ~ MASTER"),
        )
        .unwrap();
    h.app.browser.show_node(list);
    h.frame();
    assert!(h.app.browser.view_ids().is_empty(), "no master deck yet");
    h.app.load_from_library(0, slow);
    h.until("deck A is free", |app| {
        app.decks[0].track_id() == Some(slow) && !app.decks[0].is_busy()
    });
    h.press(Action::Master { deck: 0 });
    h.until_engine("deck A is the tempo master", |s| s.sync.master == Some(0));
    h.until("the list holds the track at the master tempo", |app| {
        app.browser.view_ids() == [slow]
    });
    h.app.load_from_library(0, fast);
    h.until("the list follows the faster track", |app| {
        app.browser.view_ids() == [fast]
    });
}

#[test]
fn a_track_without_stems_plays_its_mix_while_its_stems_are_separated() {
    let mut h = Harness::new("live-stems");
    let ids = h.tracks(&["plain", "next"]);
    h.app.load_from_library(0, ids[0]);
    h.until("deck A loads", |app| {
        app.decks[0].track_id() == Some(ids[0]) && !app.decks[0].is_busy()
    });
    h.until_engine("the engine has the track", |s| s.decks[0].loaded);
    h.frame();
    assert!(
        !h.app.engine_state().decks[0].stems,
        "without the model nothing starts"
    );
    let ctx = h.ctx.clone();
    h.app.start_live_stems(0, &ctx);
    h.until_engine("the deck takes the stems to come", |s| s.decks[0].stems);
    assert!(h.app.decks[0].growing().is_some(), "the lanes show them");
    h.until("the job ends without a model", |app| {
        app.browser.stem_jobs().live_growing(0).is_none()
    });
    let state = h.app.engine_state();
    assert!(
        state.decks[0].stems && state.decks[0].loaded,
        "the mix plays on"
    );
    h.app.load_from_library(0, ids[1]);
    h.until("deck A loads the next track", |app| {
        app.decks[0].track_id() == Some(ids[1]) && !app.decks[0].is_busy()
    });
    h.until_engine("a plain track again", |s| {
        s.decks[0].loaded && !s.decks[0].stems
    });
    assert!(h.app.decks[0].growing().is_none());
}

/// The stem lanes of deck A as drawn: each lane's rect and the width its
/// stem's waveform is drawn over.
fn lanes_of_a(h: &Harness) -> Vec<(egui::Rect, f32)> {
    h.app.decks[0]
        .lanes_drawn
        .iter()
        .map(|(rect, drawn)| (*rect, drawn.iter().map(|(x0, x1)| x1 - x0).sum()))
        .collect()
}

#[test]
fn the_stem_lanes_fill_in_as_the_stems_are_separated() {
    use std::sync::Arc;

    use fades_engine::{STEMS, StemBlock};

    let mut h = Harness::new("live-stem-lanes");
    h.big_view_in_decks();
    h.app.settings.auto_analyze_on_load = false;
    let file = click_wav(&h.dir, "plain", 120, 6);
    let ids = h.app.browser.add_files(std::slice::from_ref(&file));
    h.app.load_from_library(0, ids[0]);
    h.until("deck A loads", |app| {
        app.decks[0].track_id() == Some(ids[0]) && !app.decks[0].is_busy()
    });
    h.until_engine("the engine has the track", |s| s.decks[0].loaded);
    let deck = &mut h.app.decks[0];
    deck.set_parts(
        deck.parts()
            .with_big_view(crate::deck_view::BigView::StemLanes),
    );
    let ctx = h.ctx.clone();
    h.app.start_live_stems(0, &ctx);
    h.until("the job ends without a model", |app| {
        app.browser.stem_jobs().live_growing(0).is_none()
    });
    h.frame();
    assert_eq!(
        h.app.decks[0].shape().big_in_deck(),
        crate::deck_view::BigView::StemLanes,
        "the deck has the place of the lanes"
    );
    assert!(
        !h.app.decks[0].lanes_ready(),
        "nothing separated: the track's waveform"
    );
    assert_eq!(lanes_of_a(&h), Vec::new(), "no lanes yet");
    let waiting = h.app.decks[0].wave_drawn.expect("the track's waveform");
    let growing = Arc::clone(h.app.decks[0].growing().expect("stems to come"));
    assert!(growing.blocks() > 3, "a track of several blocks");
    let mut seen: Vec<Vec<(egui::Rect, f32)>> = Vec::new();
    for b in 0..growing.blocks() {
        let samples = 2 * growing.block_frames(b).len();
        let block = StemBlock::new(std::array::from_fn::<_, STEMS, _>(|_| {
            vec![0.25; samples].into_boxed_slice()
        }));
        assert!(growing.publish(b, Arc::new(block)));
        h.frame();
        assert!(h.app.decks[0].lanes_ready(), "block {b}: the lanes");
        seen.push(lanes_of_a(&h));
    }
    let first = &seen[0];
    assert_eq!(first.len(), STEMS, "four lanes from the first block on");
    let lanes = first.iter().map(|l| l.0).reduce(egui::Rect::union);
    assert_eq!(lanes, Some(waiting), "the lanes take the waveform's place");
    for (b, lanes) in seen.iter().enumerate() {
        let rects: Vec<_> = lanes.iter().map(|l| l.0).collect();
        let at_first: Vec<_> = first.iter().map(|l| l.0).collect();
        assert_eq!(rects, at_first, "block {b}: the lanes do not move");
        for (lane, (rect, drawn)) in lanes.iter().enumerate() {
            assert!(
                *drawn > 0.0 && *drawn <= rect.width(),
                "block {b}, lane {lane}: {drawn} of {}",
                rect.width()
            );
        }
    }
    // The window shows the first seconds: the first blocks widen what is
    // drawn, each lane alike.
    for (b, pair) in seen.windows(2).take(2).enumerate() {
        for (lane, (before, after)) in pair[0].iter().zip(&pair[1]).enumerate() {
            assert!(
                after.1 > before.1,
                "block {}, lane {lane}: the drawn part grows: {} -> {}",
                b + 1,
                before.1,
                after.1
            );
        }
    }
}

/// The release database through a fake network: every search finds one release.
struct OneRelease;

impl fades_library::retag::client::Transport for OneRelease {
    fn send(
        &self,
        request: &fades_library::retag::client::Request,
    ) -> Result<fades_library::retag::client::Response, String> {
        assert!(
            request
                .url
                .starts_with("https://api.discogs.com/database/search")
        );
        let body = r#"{"results": [{"id": 2, "master_id": 9, "title": "Aero - Shoulder EP",
            "year": "2019", "format": ["File"], "country": "UK", "label": ["Ridge Lines (2)"],
            "catno": "RL 4", "genre": ["Electronic"], "style": ["Techno"]}]}"#;
        Ok(fades_library::retag::client::Response {
            status: 200,
            headers: Vec::new(),
            body: body.to_owned(),
        })
    }
}

#[test]
fn a_lookup_keeps_its_answer_and_fills_only_empty_fields() {
    use fades_library::TextField;
    let mut h = Harness::new("retag");
    let id = h.tracks(&["A"])[0];
    let keys = h.dir.join("keys");
    h.app
        .browser
        .retag_offline(std::sync::Arc::new(OneRelease), keys);
    h.app
        .browser
        .set_tag_writing(false, fades_formats::nml::KeyNotation::OpenKey);
    h.app
        .browser
        .set_text_for_tests(id, TextField::Artist, "Aero");
    h.app
        .browser
        .set_text_for_tests(id, TextField::Title, "Come Again (Original Mix)");
    h.app
        .browser
        .set_text_for_tests(id, TextField::Label, "Mine");
    h.app.browser.look_up(&[id]);
    h.until("the lookup ends", |app| !app.browser.retag_running());
    assert_eq!(h.app.browser.retag_report(), Some("Found on Discogs"));
    let plan = h.app.browser.fill_plan(None);
    assert_eq!(plan.len(), 1);
    assert_eq!(h.app.browser.apply_fill(&plan), 1);
    let row = h.app.browser.library_track(id).unwrap();
    assert_eq!(row.catalog_no, "RL 4");
    assert_eq!(row.genre, "Techno");
    assert_eq!(row.label, "Mine", "a field the user filled stays");
    assert!(
        h.app.browser.fill_plan(None).is_empty(),
        "nothing left to fill"
    );
}

/// An add-on whose catalogue has no keys yet: it says what it needs.
struct Unkeyed;

impl crate::addon::TrackCatalogue for Unkeyed {
    fn name(&self) -> String {
        "Elsewhere".into()
    }
    fn ready(&self) -> bool {
        false
    }
    fn not_ready_note(&self) -> Option<String> {
        Some("Elsewhere needs its key.".into())
    }
    fn per_run(&self) -> usize {
        1
    }
    fn session(&self, _: crate::addon::RunContext) -> Box<dyn crate::addon::CatalogueSession> {
        unreachable!("never ready")
    }
}

struct BringsUnkeyed;

impl crate::addon::Addon for BringsUnkeyed {
    fn name(&self) -> String {
        "brings-unkeyed".into()
    }
    fn track_catalogue(&self) -> Option<std::sync::Arc<dyn crate::addon::TrackCatalogue>> {
        Some(std::sync::Arc::new(Unkeyed))
    }
}

#[test]
fn a_lookup_says_what_an_add_ons_catalogue_still_needs_and_runs_without_it() {
    let (mut h, [a, _]) = retag_harness("retag-unkeyed", std::sync::Arc::new(OneRelease));
    crate::addon::register(vec![Box::new(BringsUnkeyed)]);
    h.app.browser.look_up(&[a]);
    h.until("the lookup ends", |app| !app.browser.retag_running());
    crate::addon::unregister_all();
    assert!(
        h.app
            .browser
            .activity
            .entries()
            .any(|e| e.text == "Elsewhere needs its key."),
        "the note is said"
    );
    assert_eq!(h.app.browser.retag_report(), Some("Found on Discogs"));
}

#[test]
fn without_an_add_on_a_lookup_names_no_catalogue() {
    let (mut h, [a, _]) = retag_harness("retag-alone", std::sync::Arc::new(OneRelease));
    crate::addon::unregister_all();
    h.app.browser.look_up(&[a]);
    h.until("the lookup ends", |app| !app.browser.retag_running());
    assert!(
        !h.app
            .browser
            .activity
            .entries()
            .any(|e| e.text.contains("needs")),
        "nothing to say"
    );
    assert_eq!(h.app.browser.retag_report(), Some("Found on Discogs"));
}

#[test]
fn an_add_ons_new_files_are_looked_up_and_filled_by_themselves() {
    let (mut h, [a, b]) = retag_harness("retag-new", std::sync::Arc::new(OneRelease));
    crate::addon::unregister_all();
    let path = |h: &Harness, id| PathBuf::from(h.app.browser.library_track(id).unwrap().path);
    let files = [path(&h, a), h.dir.join("not here yet.wav")];
    crate::addon::Host::look_up_new(&mut *h.app, &files);
    h.frame();
    h.until("the lookup ends", |app| {
        !app.browser.retag_running() && app.browser.library_track(a).unwrap().genre == "Techno"
    });
    assert_eq!(h.app.browser.retag_report(), None, "no window over the set");
    let genre = |h: &Harness, id| h.app.browser.library_track(id).unwrap().genre;
    assert_eq!(genre(&h, b), "", "the other track was not asked about");
    crate::addon::Host::look_up_new(&mut *h.app, &files[..1]);
    h.frame();
    assert!(!h.app.browser.retag_running(), "answered: not asked again");

    // Looked up by hand before, its answer never taken.
    h.app.browser.look_up(&[b]);
    h.until("the lookup ends", |app| !app.browser.retag_running());
    h.frame();
    assert_eq!(genre(&h, b), "", "a lookup by hand fills nothing");
    let files = [path(&h, b)];
    crate::addon::Host::look_up_new(&mut *h.app, &files);
    h.frame();
    assert!(!h.app.browser.retag_running(), "answered: not asked again");
    assert_eq!(genre(&h, b), "Techno", "filled from the answer it had");
}

/// Two tracks with an artist and a title, looked up through `transport`.
fn retag_harness(
    name: &str,
    transport: std::sync::Arc<dyn fades_library::retag::client::Transport>,
) -> (Harness, [i64; 2]) {
    use fades_library::TextField;
    let mut h = Harness::new(name);
    let ids = h.tracks(&["A", "B"]);
    let keys = h.dir.join("keys");
    h.app.browser.retag_offline(transport, keys);
    h.app
        .browser
        .set_tag_writing(false, fades_formats::nml::KeyNotation::OpenKey);
    for (&id, title) in ids.iter().zip(["Come Again", "Go Again"]) {
        h.app
            .browser
            .set_text_for_tests(id, TextField::Artist, "Aero");
        h.app
            .browser
            .set_text_for_tests(id, TextField::Title, title);
    }
    (h, [ids[0], ids[1]])
}

#[test]
fn a_look_up_asked_while_one_runs_waits_on_the_tagging_page() {
    let (mut h, [a, b]) = retag_harness("retag-queue", std::sync::Arc::new(OneRelease));
    h.app.browser.look_up(&[a]);
    h.app.browser.look_up(&[b]);
    h.app.browser.look_up(&[a, b]);
    assert_eq!(
        h.app.browser.retag_waiting(),
        [a, b],
        "the running track, then the one queued; none twice"
    );
    h.until("both lookups end", |app| {
        !app.browser.retag_running() && app.browser.retag_waiting().is_empty()
    });
    for id in [a, b] {
        let stored = h
            .app
            .browser
            .with_lib_value(|lib| lib.lookup_of(id))
            .unwrap();
        assert!(stored.is_some(), "track {id} has its answer");
    }
}

/// [`OneRelease`] that answers only once `open` is set: no answer can come
/// before a test lets it.
struct Gated {
    open: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl fades_library::retag::client::Transport for Gated {
    fn send(
        &self,
        request: &fades_library::retag::client::Request,
    ) -> Result<fades_library::retag::client::Response, String> {
        while !self.open.load(std::sync::atomic::Ordering::Acquire) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        OneRelease.send(request)
    }
}

#[test]
fn a_lookup_cut_short_goes_on_at_the_next_start() {
    use std::sync::atomic::{AtomicBool, Ordering};
    // No answer before the restart: the first run's thread outlives the
    // job it is dropped with, and could store one on a busy machine.
    let open = std::sync::Arc::new(AtomicBool::new(false));
    let gated = Gated { open: open.clone() };
    let (mut h, [a, b]) = retag_harness("retag-resume", std::sync::Arc::new(gated));
    h.app.browser.look_up(&[a, b]);
    // Closed before any answer came.
    h.app.browser.restart_lookups_for_tests();
    h.frame();
    assert_eq!(
        h.app.browser.retag_waiting(),
        [a, b],
        "asked again at the start"
    );
    open.store(true, Ordering::Release);
    h.until("the lookup ends", |app| !app.browser.retag_running());
    for id in [a, b] {
        let stored = h
            .app
            .browser
            .with_lib_value(|lib| lib.lookup_of(id))
            .unwrap();
        assert!(stored.is_some(), "track {id} has its answer");
    }
    let left = h
        .app
        .browser
        .with_lib_value(|lib| lib.lookups_waiting())
        .unwrap();
    assert!(left.is_empty(), "answered: nothing waits");
    // Stopped: for good.
    h.app.browser.look_up(&[a]);
    h.app.browser.stop_lookup();
    h.app.browser.restart_lookups_for_tests();
    h.frame();
    assert!(
        !h.app.browser.retag_running(),
        "a stopped lookup does not come back"
    );
}

/// The release database out of reach: the review's tracklists do not come.
struct NoNetwork;

impl fades_library::retag::client::Transport for NoNetwork {
    fn send(
        &self,
        _: &fades_library::retag::client::Request,
    ) -> Result<fades_library::retag::client::Response, String> {
        Err("offline".to_owned())
    }
}

#[test]
fn the_tagging_page_reviews_the_doubtful_matches() {
    use fades_library::retag::store::{Answer, Stored};
    let (mut h, [a, b]) = retag_harness("retag-review", std::sync::Arc::new(NoNetwork));
    for (id, confidence) in [(a, 0.4), (b, 0.7)] {
        let stored = Stored {
            track_id: id,
            answer: Answer::Review,
            confidence: Some(confidence),
            found: None,
            candidates: vec![fades_library::retag::discogs::Candidate::default()],
            error: String::new(),
            looked_up_at: 0.0,
        };
        h.app
            .browser
            .with_lib_value(|lib| lib.save_lookup(&stored))
            .unwrap();
    }
    h.app.browser.open_tagging_page();
    assert!(h.app.browser.tagging_page_shown());
    assert_eq!(
        h.app.browser.retag_review_tracks(),
        Some(vec![b, a]),
        "the review opens with the page, surest first"
    );
    h.frame();
    h.app.browser.review_none_of_these();
    assert_eq!(h.app.browser.retag_review_tracks(), Some(vec![a]));
    let skipped = h
        .app
        .browser
        .with_lib_value(|lib| lib.lookup_of(b))
        .unwrap()
        .map(|s| s.answer);
    assert_eq!(
        skipped,
        Some(Answer::Skipped),
        "none of these: kept as such"
    );
    h.frame();
    assert_eq!(h.app.browser.retag_fill_shown(), None, "no fill asked");
}

#[test]
fn load_as_track_leaves_the_deck_without_realtime_stems() {
    let mut h = Harness::new("load as track");
    let ids = h.tracks(&["plain"]);
    h.app.settings.stems_default_load = crate::stems::DefaultLoad::Stems;
    h.app
        .load_from_library_as(0, ids[0], crate::stems::LoadAs::Track);
    assert!(!h.app.decks[0].stems_wanted, "asked for the plain track");
    h.app.load_from_library(0, ids[0]);
    assert!(h.app.decks[0].stems_wanted, "a normal load asks for stems");
}

#[test]
fn a_deck_restored_in_sync_stays_in_sync_when_a_track_loads() {
    let mut h = Harness::new("sync-restore");
    let ids = h.tracks(&["one"]);
    let mut status = h.app.settings.status.clone();
    status.decks[0].synced = true;
    h.app.settings.status = status;
    h.app.restore_status();
    h.frame();
    h.frame();
    assert!(
        h.app.engine_state().sync.synced[0],
        "back on after the restart"
    );
    h.app.load_from_library(0, ids[0]);
    h.until("deck A loads", |app| {
        app.decks[0].track_id() == Some(ids[0]) && !app.decks[0].is_busy()
    });
    h.until_engine("the engine has the track", |s| s.decks[0].loaded);
    h.frame();
    h.frame();
    assert!(h.app.engine_state().sync.synced[0], "still on with a track");
}

#[test]
fn play_and_cue_mutes_cues_syncs_and_plays_a_load_from_next() {
    use crate::automation::Mode;
    let mut h = Harness::new("auto-play-cue");
    let ids = h.tracks(&["A", "B"]);
    h.app.settings.automation.mode = Mode::PlayCue;
    h.frame();
    h.app.load_match(1, ids[1], crate::stems::LoadAs::Primary);
    h.until_engine("deck B plays", |s| s.decks[1].playing);
    let mixer = h.app.mixer.status();
    assert!(mixer.fader[1].abs() < 1e-6, "its fader went down");
    assert_eq!((mixer.cue[0], mixer.cue[1]), (false, true));
    assert!(h.app.engine_state().sync.synced[1]);
}

#[test]
fn off_loads_without_touching_the_mixer() {
    let mut h = Harness::new("auto-off");
    let id = h.tracks(&["A"])[0];
    h.frame();
    h.app.load_from_library(0, id);
    h.until_engine("deck A loads", |s| s.decks[0].loaded);
    for _ in 0..80 {
        h.frame();
    }
    assert!(!h.app.engine_state().decks[0].playing);
    assert!((h.app.mixer.status().fader[0] - 1.0).abs() < 1e-6);
}

#[test]
fn automix_kills_the_bass_then_ramps_the_fader_to_full() {
    use crate::automation::Mode;
    let mut h = Harness::new("auto-mix");
    let id = h.tracks(&["A"])[0];
    h.app.settings.automation.mode = Mode::AutoMix;
    h.app.settings.automation.ramp_bars = 2;
    h.frame();
    h.app.load_match(0, id, crate::stems::LoadAs::Primary);
    h.frame();
    assert!(
        h.app.mixer.status().eq[0][0].abs() < 1e-6,
        "bass killed at load"
    );
    h.until("the fader rises", |app| app.mixer.status().fader[0] > 0.0);
    h.until("the ramp ends", |app| {
        (app.mixer.status().fader[0] - 1.0).abs() < 1e-6
    });
    assert!(
        (h.app.mixer.status().eq[0][0] - 0.5).abs() < 1e-6,
        "bass back"
    );
}

#[test]
fn the_auto_button_cycles_and_off_cancels() {
    use crate::automation::Mode;
    use crate::browser::auto_button::AutoRequest;
    let mut h = Harness::new("auto-button");
    h.app.automation_request(AutoRequest::Cycle);
    assert_eq!(h.app.settings.automation.mode, Mode::PlayCue);
    h.app.automation_request(AutoRequest::Choose(Mode::AutoDj));
    h.frame();
    assert_eq!(h.app.browser.auto_button.view.mode, Mode::AutoDj);
}

#[test]
fn auto_dj_loads_the_next_track_on_a_free_deck() {
    use crate::automation::Mode;
    use crate::browser::auto_button::AutoRequest;
    let mut h = Harness::new("auto-dj");
    let ids = h.tracks(&["A", "B", "C"]);
    h.frame();
    h.app.load_from_library(0, ids[0]);
    h.until_engine("deck A loads", |s| s.decks[0].loaded);
    h.app.outbox.push(fades_engine::Command::Sync(
        fades_engine::SyncCommand::SetMaster(Some(0)),
    ));
    h.app.outbox.push(fades_engine::Command::Deck(
        0,
        fades_engine::DeckCommand::Play,
    ));
    h.app.flush();
    h.until_engine("deck A plays", |s| s.decks[0].playing);
    h.app.automation_request(AutoRequest::Choose(Mode::AutoDj));
    h.until("Auto DJ loads deck B", |app| {
        app.decks[1]
            .track_id()
            .is_some_and(|t| t == ids[1] || t == ids[2])
    });
}

#[test]
fn the_first_grid_edit_stores_the_map_and_takes_the_marker_cues_in() {
    use fades_library::CuePoint;
    let mut h = Harness::new("tempo-map");
    let id = h.tracks(&["A"])[0];
    let lib = h.app.browser.library().unwrap();
    lib.save_analysis(
        id,
        &fades_library::AnalysisUpdate {
            bpm: Some(120.0),
            grid_anchor_s: Some(0.1),
            ..fades_library::AnalysisUpdate::default()
        },
    )
    .unwrap();
    // A grid marker on pad 4, four beats on, a little slower: two pins.
    let marker = CuePoint {
        kind: CuePoint::GRID,
        name: String::new(),
        start_s: 2.15,
        len_s: 0.0,
        hotcue: Some(3),
        display_order: 0,
        repeats: -1,
        color: None,
    };
    lib.save_cues(id, std::slice::from_ref(&marker)).unwrap();
    let legacy = fades_formats::tempo::TempoMap::from_legacy(120.0, 0.1, &[2.15]).unwrap();
    h.app.load_from_library(0, id);
    h.until_grid(0, "the marked grid reaches deck A", |g| {
        g.to_map().as_ref() == Some(&legacy)
    });
    h.app
        .edit_grid(0, crate::grid_edit::GridEdit::MoveMarker(1));
    h.app.flush();
    let moved = legacy.with_anchor_moved(0, 0.1 + 0.010).unwrap();
    h.until_grid(0, "the first marker moves", |g| {
        g.to_map().as_ref() == Some(&moved)
    });
    let lib = h.app.browser.library().unwrap();
    assert_eq!(lib.tempo_map(id).unwrap(), Some(moved.clone()));
    assert!(
        lib.cues(id)
            .unwrap()
            .iter()
            .all(|c| c.kind != CuePoint::GRID),
        "the marker is a pin of the map now"
    );
    let deck_cues = h.app.decks[0].cues().unwrap();
    assert!(deck_cues.cues().all(|c| c.kind != CuePoint::GRID));
    let row = h.app.browser.library_track(id).unwrap();
    assert_eq!(row.grid_anchor_s, Some(0.1 + 0.010));
    // Four beats in 2.04 s: the only tempo inside the half-second file.
    assert_eq!(fades_library::grid::bpm_text(&row), "117.65");

    h.app.undo();
    h.app.flush();
    h.until_grid(0, "the marker moves back", |g| {
        g.to_map().as_ref() == Some(&legacy)
    });
    let lib = h.app.browser.library().unwrap();
    assert_eq!(lib.tempo_map(id).unwrap(), Some(legacy));
}

#[test]
fn fixing_the_phase_moves_the_decks_grid_and_stores_it() {
    let mut h = Harness::new("phase-fix");
    let id = h.tracks(&["A"])[0];
    let lib = h.app.browser.library().unwrap();
    lib.save_analysis(
        id,
        &fades_library::AnalysisUpdate {
            bpm: Some(120.0),
            grid_anchor_s: Some(1.0),
            ..fades_library::AnalysisUpdate::default()
        },
    )
    .unwrap();
    h.app.load_from_library(0, id);
    h.until_grid(0, "the grid reaches deck A", |g| {
        (g.anchor_s() - 1.0).abs() < 1e-9
    });
    h.app.decks[0].phase_fix = Some(0.25);
    h.app
        .edit_grid(0, crate::grid_edit::GridEdit::FixPhase(0.25));
    h.app.flush();
    h.until_grid(0, "the grid moves", |g| (g.anchor_s() - 1.125).abs() < 1e-9);
    assert_eq!(h.app.decks[0].phase_fix, None, "the old reading is gone");
    let row = h.app.browser.library_track(id).unwrap();
    assert!((row.grid_anchor_s.unwrap() - 1.125).abs() < 1e-9);
}

#[test]
fn the_date_lists_of_earlier_versions_go_at_start_and_none_are_made() {
    use fades_library::NodeKind;
    let mut h = Harness::new("date-lists");
    h.tracks(&["A"]);
    let lib = h.app.browser.library().unwrap();
    let root = lib
        .create_node(None, NodeKind::Folder, "Dates", None)
        .unwrap();
    let imported = lib
        .create_node(Some(root), NodeKind::Folder, "Imported", None)
        .unwrap();
    lib.create_node(
        Some(imported),
        NodeKind::Smartlist,
        "imported-2026-07 to 09",
        Some("$IMPORTDATE > 2026-06-30 & $IMPORTDATE < 2026-10-01"),
    )
    .unwrap();
    h.frame();
    h.tracks(&["B"]);
    h.frame();
    let nodes = h.app.browser.library().unwrap().nodes().unwrap();
    assert!(
        nodes
            .iter()
            .all(|n| n.kind != NodeKind::Smartlist && n.kind != NodeKind::Folder),
        "the old lists and their folders went, and no new ones came: {nodes:?}"
    );
}

/// Ten automatic cues (more than the hotcue slots) on a 120 BPM grid,
/// stored for `id` as found on that grid.
fn store_automatic_cues(h: &mut Harness, id: i64) -> Vec<f64> {
    use fades_library::automatic_cues::{self, AutomaticCue, AutomaticCues};
    let lib = h.app.browser.library().unwrap();
    let grid = fades_library::AnalysisUpdate {
        bpm: Some(120.0),
        grid_anchor_s: Some(0.0),
        ..fades_library::AnalysisUpdate::default()
    };
    lib.save_analysis(id, &grid).unwrap();
    // Inside the one-second test file, so the deck can play them.
    let starts: Vec<f64> = (1..=10).map(|i| f64::from(i) * 0.08).collect();
    let cues = starts
        .iter()
        .enumerate()
        .map(|(i, &start_s)| AutomaticCue {
            start_s,
            kind: if i % 2 == 0 {
                automatic_cues::BREAK
            } else {
                automatic_cues::DROP
            }
            .into(),
            name: None,
            strength: 0.5,
        })
        .collect();
    let found = AutomaticCues {
        grid: Some((120.0, 0.0)),
        map: None,
        cues,
    };
    lib.save_automatic_cues(id, &found).unwrap();
    h.app.browser.refresh_track(id);
    starts
}

#[test]
fn automatic_cues_reach_the_deck_and_write_no_hotcue() {
    let mut h = Harness::new("automatic-cues");
    // By hand here: the empty slots stay empty.
    h.app.settings.fill_hotcues = false;
    let id = h.tracks(&["A"])[0];
    store_automatic_cues(&mut h, id);
    h.app.load_from_library(0, id);
    h.until("deck A loads", |app| app.decks[0].track_id() == Some(id));
    h.until_engine("the engine has the track", |state| state.decks[0].loaded);
    h.until("the deck has the automatic cues", |app| {
        app.decks[0].automatic.cues.len() == 10
    });
    assert!(
        h.app
            .browser
            .library_cues(id)
            .iter()
            .all(|c| c.hotcue.is_none()),
        "no hotcue was written"
    );
    let kept = h.app.browser.automatic_cues(id);
    assert_eq!(kept.len(), 10, "the automatic cues stay as they are");
}

/// A 480 BPM grid (a beat is an eighth of a second), a section map found
/// on it (intro, build, drop), the drops and breaks found with it, and a
/// hotcue of the user's own in slot 2.
fn track_with_sections(h: &mut Harness, id: i64) {
    use fades_library::automatic_cues::{AutomaticCue, AutomaticCues, BREAK, DROP, SECTION};
    let lib = h.app.browser.library().unwrap();
    let grid = fades_library::AnalysisUpdate {
        bpm: Some(480.0),
        grid_anchor_s: Some(0.0),
        ..fades_library::AnalysisUpdate::default()
    };
    lib.save_analysis(id, &grid).unwrap();
    let cue = |start_s: f64, kind: &str, name: Option<&str>| AutomaticCue {
        start_s,
        kind: kind.into(),
        name: name.map(str::to_owned),
        strength: 0.0,
    };
    let found = AutomaticCues {
        grid: Some((480.0, 0.0)),
        map: None,
        cues: vec![
            cue(0.2, SECTION, Some("intro")),
            cue(0.3, BREAK, None),
            cue(0.5, SECTION, Some("build")),
            cue(0.6, DROP, None),
            cue(0.8, SECTION, Some("drop")),
        ],
    };
    lib.save_automatic_cues(id, &found).unwrap();
    let mine = fades_library::CuePoint {
        kind: fades_library::CuePoint::CUE,
        name: "Mine".into(),
        start_s: 0.0,
        len_s: 0.0,
        hotcue: Some(1),
        display_order: 1,
        repeats: -1,
        color: None,
    };
    lib.save_cues(id, &[mine]).unwrap();
    h.app.browser.refresh_track(id);
}

/// The stored hotcues of `id` by slot: (slot, name, start).
fn stored_hotcues(app: &App, id: i64) -> Vec<(u8, String, f64)> {
    let mut out: Vec<(u8, String, f64)> = app
        .browser
        .library_cues(id)
        .into_iter()
        .filter_map(|c| c.hotcue.map(|s| (s, c.name, c.start_s)))
        .collect();
    out.sort_by_key(|c| c.0);
    out
}

fn named(slots: &[(u8, &str, f64)]) -> Vec<(u8, String, f64)> {
    slots
        .iter()
        .map(|&(s, n, t)| (s, n.to_owned(), t))
        .collect()
}

#[test]
fn empty_hotcue_slots_fill_with_section_starts_on_load() {
    let mut h = Harness::new("fill-hotcues");
    // A chosen tempo range: the 480 BPM test grid is not halved at start.
    h.app.settings.bpm_range_mode = 8;
    let ids = h.tracks(&["A", "B"]);
    for &id in &ids {
        track_with_sections(&mut h, id);
    }
    h.app.load_from_library(0, ids[0]);
    h.until("the section cues are stored", |app| {
        stored_hotcues(app, ids[0]).len() == 4
    });
    assert_eq!(
        stored_hotcues(&h.app, ids[0]),
        named(&[
            (0, "auto: Intro", 0.2),
            (1, "Mine", 0.0),
            (2, "auto: Build", 0.5),
            (3, "auto: Drop", 0.8),
        ]),
        "the user's slot 2 stays"
    );
    assert!(
        h.app
            .browser
            .library_cues(ids[0])
            .iter()
            .filter(|c| c.name.starts_with("auto: "))
            .all(|c| c.kind == fades_library::CuePoint::SECTION),
        "typed as section starts"
    );
    h.until_engine("the deck has them", |state| {
        state.decks[0].hotcues[2].is_some_and(|p| (p.start_s - 0.5).abs() < 1e-9)
    });
    // The user clears slot 3: loading the track again leaves it empty.
    h.press(Action::DeleteHotcue { deck: 0, slot: 2 });
    h.until("the cleared slot is stored", |app| {
        stored_hotcues(app, ids[0]).iter().all(|c| c.0 != 2)
    });
    h.app.load_from_library(1, ids[0]);
    h.until("deck B loads", |app| {
        app.decks[1].track_id() == Some(ids[0])
    });
    for _ in 0..10 {
        h.frame();
    }
    let slots: Vec<u8> = stored_hotcues(&h.app, ids[0]).iter().map(|c| c.0).collect();
    assert_eq!(slots, [0, 1, 3], "the slot the user cleared stays empty");
    // Switched off, nothing is filled.
    h.app.settings.fill_hotcues = false;
    h.app.load_from_library(2, ids[1]);
    h.until("deck C loads", |app| {
        app.decks[2].track_id() == Some(ids[1])
    });
    for _ in 0..10 {
        h.frame();
    }
    assert_eq!(stored_hotcues(&h.app, ids[1]), named(&[(1, "Mine", 0.0)]));
}

#[test]
fn old_drop_and_break_pads_turn_into_section_starts_on_load() {
    use fades_library::CuePoint;
    use fades_library::automatic_cues::FilledSlot;
    let mut h = Harness::new("old-auto-pads");
    h.app.settings.bpm_range_mode = 8;
    let id = h.tracks(&["A"])[0];
    track_with_sections(&mut h, id);
    let pad = |name: &str, kind: i32, start_s: f64, slot: u8| CuePoint {
        kind,
        name: name.into(),
        start_s,
        len_s: 0.0,
        hotcue: Some(slot),
        display_order: i32::from(slot),
        repeats: -1,
        color: None,
    };
    // What an earlier version left: a break and a drop where it found them,
    // a drop the user renamed and a break the user moved.
    let old = [
        pad("auto: Break", CuePoint::BREAK, 0.3, 0),
        pad("auto: Drop", CuePoint::DROP, 0.6, 2),
        pad("Big drop", CuePoint::DROP, 0.95, 4),
        pad("auto: Break", CuePoint::BREAK, 0.05, 5),
    ];
    let filled = |slot: u8, start_s: f64| FilledSlot {
        slot,
        start_s: Some(start_s),
        taken_back: false,
    };
    let lib = h.app.browser.library().unwrap();
    lib.save_cues(id, &old).unwrap();
    lib.save_filled_slots(
        id,
        &[
            filled(0, 0.3),
            filled(2, 0.6),
            filled(4, 0.95),
            filled(5, 0.35),
        ],
    )
    .unwrap();
    h.app.browser.refresh_track(id);
    h.app.load_from_library(0, id);
    h.until("the old pads are swapped", |app| {
        stored_hotcues(app, id).iter().any(|c| c.1 == "auto: Intro")
    });
    assert_eq!(
        stored_hotcues(&h.app, id),
        named(&[
            (0, "auto: Intro", 0.2),
            (1, "auto: Build", 0.5),
            (2, "auto: Drop", 0.8),
            (4, "Big drop", 0.95),
            (5, "auto: Break", 0.05),
        ]),
        "renamed and moved, they are the user's"
    );
    h.until("the deck has the new pads", |app| {
        app.decks[0]
            .cues()
            .and_then(|c| c.on_slot(0))
            .is_some_and(|(_, c)| c.name == "auto: Intro")
    });
}

#[test]
fn old_controller_setups_load_into_the_controller_list() {
    use fades_control::table::{Owner, Table};
    use fades_control::{Input, InputEvent, Interaction, Mapping, MappingSet, MidiKind};
    let note = Input::Midi {
        channel: 0,
        kind: MidiKind::Note,
        number: 11,
    };
    let mut mappings = MappingSet::default_keyboard();
    mappings.push(Mapping {
        port: Some("Old Box".to_owned()),
        ..Mapping::new(
            note.clone(),
            Action::PlayPause { deck: 1 },
            Interaction::Trigger,
        )
    });
    let before_devices = MappingSet {
        mappings,
        midi_inputs: vec!["Old Box".to_owned()],
        ..MappingSet::default()
    };
    let mut before_list = before_devices.clone();
    before_list.sync_tables(&[]);
    before_list.tables.push(Table {
        id: 99,
        owner: Owner::Native("Kontrol S4 MK3".to_owned()),
        name: "Kontrol S4 MK3 (custom)".to_owned(),
        stock: Some("Kontrol S4 MK3".to_owned()),
        untouched: false,
        active: true,
        mappings: Vec::new(),
        outputs: Vec::new(),
    });
    let mut h = Harness::new("old-controllers");
    for (what, set, natives) in [
        ("saved before devices", before_devices, Vec::<String>::new()),
        (
            "saved before the list",
            before_list,
            vec!["Kontrol S4 MK3".to_owned()],
        ),
    ] {
        let json = serde_json::to_string(&set).unwrap();
        assert!(!json.contains("natives"), "{what}: {json}");
        let (old, skipped) = MappingSet::from_json(&json).unwrap();
        assert_eq!(skipped, 0, "{what}");
        h.app.controls = Some(crate::controls::Controls::detached_with(old));
        h.frame();
        let ctx = h.ctx.clone();
        let controls = h.app.controls.as_mut().unwrap();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                controls.contents(ui, &ctx, &mut |_, _, _| {});
            });
        });
        out.textures_delta.clear();
        let (rows, listed) = controls.listed();
        let rows: Vec<(&str, &str)> = rows.iter().map(|(n, t)| (n.as_str(), *t)).collect();
        assert_eq!(
            rows,
            [
                (fades_control::device::KEYBOARD, "Keyboard"),
                ("Old Box", "MIDI")
            ],
            "{what}"
        );
        assert_eq!(listed, natives, "{what}: the native it changed");
        let event = InputEvent {
            input: note.clone(),
            value: 1.0,
            raw: 127,
            pressed: Some(true),
        };
        let triggers = controls.map("Old Box", &event);
        assert!(
            triggers
                .iter()
                .any(|(a, _)| *a == Action::PlayPause { deck: 1 }),
            "{what}: its mapping still works"
        );
        h.frame();
    }
}

#[test]
fn suggest_next_lists_the_matches_and_a_load_sets_the_key_shift() {
    use crate::browser::BrowserAction;
    use crate::columns::BrowserColumn;
    use crate::matching::DeckFacts;
    use fades_engine::{Command, DeckCommand};
    use fades_library::AnalysisUpdate;

    let mut h = Harness::new("suggest-next");
    // The source, the same key, a key a semitone away; all at 128.
    let ids = h
        .app
        .browser
        .with_lib_value(|lib| {
            let files = ["a", "b", "c"].map(|n| {
                (
                    PathBuf::from(format!("/m/{n}.mp3")),
                    fades_library::FileFacts::default(),
                )
            });
            let ids: Vec<i64> = lib
                .add_read_files(files.into())?
                .into_iter()
                .flatten()
                .collect();
            for (&id, key) in ids.iter().zip([9u8, 9, 10]) {
                let update = AnalysisUpdate {
                    bpm: Some(128.0),
                    musical_key: Some(key),
                    ..AnalysisUpdate::default()
                };
                lib.save_analysis(id, &update)?;
            }
            Ok(ids)
        })
        .unwrap();
    h.app.browser.refresh();
    h.app.browser.toggle_matching();
    let mut decks = [DeckFacts::default(); 4];
    decks[0] = DeckFacts {
        track: Some(ids[0]),
        playing: true,
        on_air: true,
        bpm: Some(128.0),
    };
    h.app.browser.set_decks(decks, 2);
    h.app.browser.update_matches();
    assert_eq!(
        h.app.browser.view_ids(),
        &[ids[1], ids[2]],
        "best first, not the source"
    );
    let columns = h.app.browser.shown_columns(h.app.browser.columns.visible());
    assert!(
        columns.contains(&BrowserColumn::BpmMatch) && columns.contains(&BrowserColumn::KeyMatch)
    );

    let mut actions = vec![BrowserAction::Load {
        deck: 1,
        track: ids[2],
    }];
    h.app.browser.mark_match_loads(&mut actions);
    assert!(matches!(
        actions[0],
        BrowserAction::LoadMatch {
            deck: 1,
            mode: None,
            ..
        }
    ));
    assert_eq!(h.app.browser.match_shift(ids[2]), -1);
    h.app.outbox.clear();
    h.app.handle_browser_actions(actions);
    assert!(h.app.outbox.iter().any(|c| matches!(
        c,
        Command::Deck(1, DeckCommand::SetKeyAdjust(s)) if (*s + 1.0).abs() < 1e-6
    )));
    assert!(
        h.app
            .outbox
            .iter()
            .any(|c| matches!(c, Command::Deck(1, DeckCommand::SetKeylock(true))))
    );

    h.app.browser.toggle_matching();
    let columns = h.app.browser.shown_columns(h.app.browser.columns.visible());
    assert!(!columns.contains(&BrowserColumn::KeyMatch));

    // The same track from the plain list: no key shift, the keylock left
    // alone.
    let mut actions = vec![BrowserAction::Load {
        deck: 2,
        track: ids[2],
    }];
    h.app.browser.mark_match_loads(&mut actions);
    h.app.outbox.clear();
    h.app.handle_browser_actions(actions);
    assert!(h.app.watch[2].is_some(), "the deck loads it");
    assert!(h.app.outbox.iter().any(|c| matches!(
        c,
        Command::Deck(2, DeckCommand::SetKeyAdjust(s)) if s.abs() < 1e-6
    )));
    assert!(
        !h.app
            .outbox
            .iter()
            .any(|c| matches!(c, Command::Deck(2, DeckCommand::SetKeylock(_))))
    );
}

#[test]
fn auto_acts_only_on_loads_from_next() {
    use crate::automation::Mode;
    let mut h = Harness::new("auto-next-only");
    let ids = h.tracks(&["A", "B"]);
    h.app.settings.automation.mode = Mode::PlayCue;
    h.frame();
    h.app.load_from_library(0, ids[0]);
    h.until_engine("deck A loads", |s| s.decks[0].loaded);
    for _ in 0..80 {
        h.frame();
    }
    assert!(
        !h.app.engine_state().decks[0].playing,
        "a load from the collection stays put"
    );
    assert!(
        (h.app.mixer.status().fader[0] - 1.0).abs() < 1e-6,
        "its fader too"
    );
    h.app
        .handle_browser_actions(vec![crate::browser::BrowserAction::LoadMatch {
            deck: 1,
            track: ids[1],
            mode: None,
        }]);
    h.until_engine("deck B plays", |s| s.decks[1].playing);
    let mixer = h.app.mixer.status();
    assert!(mixer.fader[1].abs() < 1e-6, "its fader went down");
    assert_eq!((mixer.cue[0], mixer.cue[1]), (false, true));
}

#[test]
fn a_track_without_measures_is_measured_when_a_deck_loads_it() {
    let mut h = Harness::new("measure-on-load");
    let id = h.tracks(&["A"])[0];
    h.frame();
    h.app.load_from_library(0, id);
    let start = Instant::now();
    loop {
        let measured = h
            .app
            .browser
            .library()
            .and_then(|lib| lib.measured(crate::matching::SIGNAL).ok())
            .is_some_and(|m| m.contains(&id));
        if measured {
            break;
        }
        assert!(start.elapsed() < WAIT, "timed out: its measures are stored");
        h.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn every_frame_is_watched_and_reads_the_dropout_counters() {
    let mut h = Harness::new("watchdog");
    h.frame();
    h.frame();
    let pulse = h.app.watchdog.frame.heartbeat().pulse(Instant::now());
    assert_eq!(pulse.frame, 2, "each frame starts the watch");
    assert_eq!(pulse.running, None, "and ends it");
    assert_eq!(pulse.phase, crate::watchdog::Phase::Idle);
    assert!(h.app.watchdog.audio.started(), "the counters are read");
    assert!(h.app.watchdog.stalls.started(), "and the stall counter");
    assert!(
        !h.app.watchdog.gap.waiting(),
        "nothing plays: no frame is due at once, a gap is no hitch"
    );
    let ctx = h.ctx.clone();
    h.app.watchdog_begin();
    h.app.watchdog_end(&ctx, true);
    assert!(h.app.watchdog.gap.waiting(), "a frame asking for the next");
}

#[test]
fn the_diagnose_switch_reaches_the_recorder_and_the_offline_app_records_nothing() {
    let mut h = Harness::new("diagnose");
    h.frame();
    assert!(!h.app.spikes.is_on(), "off by default");
    h.app.settings.diagnose = true;
    h.frame();
    assert!(h.app.spikes.is_on(), "the switch reaches the recorder");
    assert!(
        !fades_engine::callback_ring::enabled(),
        "the tests' app turns no recording on"
    );
    h.app.settings.diagnose = false;
    h.frame();
    assert!(!h.app.spikes.is_on());
}

#[test]
fn the_editor_deck_as_master_has_no_view_to_read() {
    let (mut app, _renderer) = App::offline();
    let mut state = fades_engine::EngineState::default();
    state.sync.master = Some(fades_engine::EDITOR);
    state.decks[fades_engine::EDITOR].keylock = true;
    app.settings.key_reference_focus = false;
    assert!(app.suggestion_master(&state).is_none());
    assert!(app.key_view(&state).reference.is_none());
}

#[test]
fn the_waveform_zoom_keys_zoom_every_deck() {
    let mut h = Harness::new("wave-zoom-keys");
    let (deck, strip) = (h.app.settings.wave_zoom_s, h.app.settings.strip_zoom_s);
    h.press(Action::WaveZoom { zoom_in: true });
    assert!(h.app.settings.wave_zoom_s < deck && h.app.settings.strip_zoom_s < strip);
    h.press(Action::WaveZoom { zoom_in: false });
    assert!(
        (h.app.settings.wave_zoom_s - deck).abs() < 1e-9,
        "− undoes +"
    );
    let keys = fades_control::MappingSet::default_keyboard();
    for (key, zoom_in) in [("-", false), ("=", true), ("Shift+=", true), ("+", true)] {
        assert!(
            keys.iter()
                .any(|m| m.input == fades_control::Input::Key(key.into())
                    && m.action == Action::WaveZoom { zoom_in }),
            "{key} is mapped"
        );
    }
}

#[test]
fn the_maximized_browser_keeps_micro_decks_and_gives_their_sizes_back() {
    use crate::deck_view::DeckSize;
    let mut h = Harness::new("browser-micro");
    h.app.settings.deck_sizes = [DeckSize::Full; fades_engine::DECKS];
    h.app.restore_deck_layouts();
    h.press(Action::BrowserView);
    assert!(!h.app.decks_hidden(), "the decks stay");
    assert!(h.app.decks.iter().all(|d| d.size() == DeckSize::Micro));
    let saved = h.app.with_real_deck_sizes(h.app.settings.clone());
    assert_eq!(
        saved.deck_sizes,
        [DeckSize::Full; fades_engine::DECKS],
        "saved: their own"
    );
    h.press(Action::BrowserView);
    assert!(h.app.decks.iter().all(|d| d.size() == DeckSize::Full));
    h.app.settings.micro_decks_with_browser = false;
    h.press(Action::BrowserView);
    assert!(
        h.app.decks_hidden(),
        "switched off: the browser fills the window"
    );
}

#[test]
fn tab_goes_to_the_next_layout() {
    use crate::layouts::{DeckSetup, ScreenLayout, add};
    let mut h = Harness::new("layout-next");
    let setup = DeckSetup::default();
    let mut two = ScreenLayout::of(&h.app.settings);
    two.deck_count = 2;
    let mut four = two.clone();
    four.deck_count = 4;
    add(&mut h.app.settings.layouts, "2", two, setup.clone()).unwrap();
    add(&mut h.app.settings.layouts, "4", four, setup).unwrap();
    let keys = fades_control::MappingSet::default_keyboard();
    assert!(
        keys.iter()
            .any(|m| m.input == fades_control::Input::Key("Tab".into())
                && m.action == Action::LayoutNext)
    );
    h.app.settings.deck_count = 2;
    assert_eq!(h.app.active_layout(), Some(0), "\"2\" is on screen");
    h.press(Action::LayoutNext);
    assert_eq!(h.app.settings.deck_count, 4);
    h.press(Action::LayoutNext);
    assert_eq!(h.app.settings.deck_count, 2, "after the last, the first");
}

#[test]
fn the_tab_key_goes_to_the_next_layout_every_time() {
    use crate::layouts::{DeckSetup, ScreenLayout, add};
    let mut h = Harness::new("tab-key-layout");
    let setup = DeckSetup::default();
    let mut two = ScreenLayout::of(&h.app.settings);
    two.deck_count = 2;
    let mut four = two.clone();
    four.deck_count = 4;
    add(&mut h.app.settings.layouts, "2", two, setup.clone()).unwrap();
    add(&mut h.app.settings.layouts, "4", four, setup).unwrap();
    h.app.settings.deck_count = 2;
    let set = fades_control::MappingSet {
        mappings: fades_control::MappingSet::default_keyboard(),
        ..fades_control::MappingSet::default()
    };
    h.app.controls = Some(crate::controls::Controls::detached_with(set));
    h.frame();
    // Enough presses for egui's own focus walk to reach the browser's
    // search field, had it taken them.
    for (n, name) in ["4", "2"].into_iter().cycle().take(40).enumerate() {
        h.tap_key(egui::Key::Tab);
        assert!(
            !h.ctx.text_edit_focused(),
            "Tab {n} put a text field in focus"
        );
        assert_eq!(h.app.layout_name_shown(), name, "after Tab {n}");
    }
}

#[test]
fn tab_cycles_the_saved_layouts_and_the_picker_names_each() {
    use crate::layouts::{DeckSetup, ScreenLayout, add};
    let mut h = Harness::new("tab-layout-names");
    let setup = DeckSetup::default();
    let mut two = ScreenLayout::of(&h.app.settings);
    two.deck_count = 2;
    let four = ScreenLayout {
        deck_count: 4,
        ..two.clone()
    };
    add(&mut h.app.settings.layouts, "2", two, setup.clone()).unwrap();
    add(&mut h.app.settings.layouts, "4", four, setup).unwrap();
    h.app.settings.show_fx = !h.app.settings.show_fx;
    h.frame();
    assert_eq!(h.app.layout_name_shown(), "Unsaved layout");
    for (n, name) in ["2", "4", "2"].into_iter().enumerate() {
        h.press(Action::LayoutNext);
        h.frame();
        assert_eq!(h.app.layout_name_shown(), name, "after Tab {n}");
    }
    h.app.settings.show_fx = !h.app.settings.show_fx;
    assert_eq!(h.app.layout_name_shown(), "Unsaved layout", "changed since");
    h.press(Action::LayoutNext);
    assert_eq!(h.app.layout_name_shown(), "4", "after the one loaded last");
}

/// A harness with the layouts "2" and "4" saved, the tick box `auto_save`.
fn two_and_four_layouts(name: &str, auto_save: bool) -> Harness {
    use crate::layouts::{DeckSetup, ScreenLayout, add};
    let mut h = Harness::new(name);
    let setup = DeckSetup::default();
    let mut two = ScreenLayout::of(&h.app.settings);
    two.deck_count = 2;
    let four = ScreenLayout {
        deck_count: 4,
        ..two.clone()
    };
    add(&mut h.app.settings.layouts, "2", two, setup.clone()).unwrap();
    add(&mut h.app.settings.layouts, "4", four, setup).unwrap();
    h.app.settings.auto_save_layouts = auto_save;
    h.frame();
    h
}

#[test]
fn a_layout_takes_a_change_as_soon_as_it_is_made_when_ticked() {
    use crate::deck_view::DeckSize;
    for auto_save in [true, false] {
        let mut h = two_and_four_layouts("layout-auto-save-now", auto_save);
        h.app.switch_layout(0);
        h.frame();
        h.app.settings.deck_sizes = [DeckSize::Micro; fades_engine::DECKS];
        h.app.restore_deck_layouts();
        h.frame();
        let saved = h.app.settings.layouts[0].layout.deck_sizes;
        assert_eq!(
            saved == [DeckSize::Micro; fades_engine::DECKS],
            auto_save,
            "ticked: {auto_save}"
        );
        if auto_save {
            assert_eq!(h.app.layout_name_shown(), "2", "still the same layout");
        }
    }
}

#[test]
fn switching_layouts_saves_the_changes_into_the_one_left_when_ticked() {
    use crate::deck_view::DeckSize;
    for auto_save in [true, false] {
        let mut h = two_and_four_layouts("layout-auto-save", auto_save);
        h.app.switch_layout(0);
        h.frame();
        assert_eq!(h.app.layout_name_shown(), "2");
        let before = h.app.settings.layouts[0].clone();
        h.app.settings.deck_sizes = [DeckSize::Micro; fades_engine::DECKS];
        h.app.restore_deck_layouts();
        assert_eq!(h.app.layout_name_shown(), "Unsaved layout");
        h.press(Action::LayoutNext);
        h.frame();
        assert_eq!(h.app.layout_name_shown(), "4", "ticked: {auto_save}");
        let two = &h.app.settings.layouts[0];
        if auto_save {
            assert_eq!(
                two.layout.deck_sizes,
                [DeckSize::Micro; fades_engine::DECKS]
            );
            assert_eq!(two.layout.deck_count, 2);
        } else {
            assert_eq!(*two, before, "not ticked: \"2\" as it was");
        }
        assert_ne!(
            h.app.settings.layouts[1].layout.deck_sizes,
            [DeckSize::Micro; fades_engine::DECKS],
            "\"4\" untouched"
        );
    }
}

#[test]
fn an_unsaved_layout_is_saved_nowhere_on_switching() {
    let mut h = two_and_four_layouts("layout-auto-save-unsaved", true);
    let before = h.app.settings.layouts.clone();
    h.app.settings.deck_count = 3;
    assert_eq!(h.app.layout_name_shown(), "Unsaved layout");
    h.press(Action::LayoutNext);
    assert_eq!(h.app.settings.layouts, before);
    h.app.settings.show_fx = !h.app.settings.show_fx;
    h.app.switch_layout(0);
    assert_eq!(
        h.app.settings.layouts, before,
        "loading the same layout again goes back to it"
    );
}

#[test]
fn the_waveforms_look_is_global_not_part_of_a_layout() {
    use crate::waveform::{WaveMode, WavePalette};
    let mut h = two_and_four_layouts("layout-wave-look", true);
    h.app.switch_layout(0);
    h.frame();
    h.app.settings.wave_palette = WavePalette::Fire;
    h.app.settings.wave_mode = WaveMode::Stems;
    h.app.settings.wave_custom = [[1, 2, 3], [4, 5, 6], [7, 8, 9]];
    h.frame();
    assert_eq!(h.app.layout_name_shown(), "2", "still \"2\"");
    h.app.switch_layout(1);
    h.frame();
    assert_eq!(h.app.layout_name_shown(), "4");
    assert_eq!(h.app.settings.wave_palette, WavePalette::Fire);
    assert_eq!(h.app.settings.wave_mode, WaveMode::Stems);
    assert_eq!(
        h.app.settings.wave_custom,
        [[1, 2, 3], [4, 5, 6], [7, 8, 9]]
    );
    let saved = serde_json::to_string(&h.app.settings.layouts).unwrap();
    for key in [
        "wave_mode",
        "overview_wave_mode",
        "wave_palette",
        "wave_custom",
    ] {
        assert!(!saved.contains(key), "{key} saved: {saved}");
    }
}

#[test]
fn space_toggles_the_browser_mode_on_and_off() {
    let set = fades_control::MappingSet {
        mappings: vec![fades_control::Mapping::new(
            fades_control::Input::Key("Space".into()),
            Action::BrowserView,
            fades_control::Interaction::Trigger,
        )],
        ..fades_control::MappingSet::default()
    };
    let mut h = Harness::new("space-browser");
    h.app.controls = Some(crate::controls::Controls::detached_with(set));
    h.frame();
    h.tap_key(egui::Key::Space);
    assert!(h.app.browser_maximized, "first Space: on");
    h.tap_key(egui::Key::Space);
    assert!(!h.app.browser_maximized, "second Space: off");
}

/// An add-on with one page that uses Space.
struct TakesSpace(std::rc::Rc<std::cell::Cell<u32>>);

impl crate::addon::Addon for TakesSpace {
    fn name(&self) -> String {
        "takes space".into()
    }

    fn pages(&self) -> Vec<crate::addon::Page> {
        vec![crate::addon::Page {
            id: "one".into(),
            ..crate::addon::Page::default()
        }]
    }

    fn takes_key(&self, id: &str, key: egui::Key) -> bool {
        id == "one" && key == egui::Key::Space
    }

    fn page_ui(&mut self, _: &str, ui: &mut egui::Ui, _: &mut dyn crate::addon::Host) {
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space)) {
            self.0.set(self.0.get() + 1);
        }
    }
}

#[test]
fn a_page_that_uses_space_gets_it_and_its_mapping_stays_quiet() {
    let set = fades_control::MappingSet {
        mappings: vec![fades_control::Mapping::new(
            fades_control::Input::Key("Space".into()),
            Action::BrowserView,
            fades_control::Interaction::Trigger,
        )],
        ..fades_control::MappingSet::default()
    };
    let pressed = std::rc::Rc::default();
    crate::addon::register(vec![Box::new(TakesSpace(std::rc::Rc::clone(&pressed)))]);
    let mut h = Harness::new("space-page");
    h.app.controls = Some(crate::controls::Controls::detached_with(set));
    h.app.browser.show_addon_page(Some(crate::addon::PageKey {
        addon: "takes space".into(),
        page: "one".into(),
    }));
    h.frame();
    h.tap_key(egui::Key::Space);
    assert!(!h.app.browser_maximized, "the page took it");
    assert_eq!(pressed.get(), 1);
    h.app.browser.show_addon_page(None);
    h.frame();
    h.tap_key(egui::Key::Space);
    assert!(h.app.browser_maximized, "the track list leaves it alone");
    assert_eq!(pressed.get(), 1);
    crate::addon::unregister_all();
}

#[test]
fn a_played_deck_starts_its_keylock_on_a_prepared_set() {
    // The offline engine prepares keylock starts between blocks
    // (`fades_engine::prepare`): a loaded deck with keylock (on by
    // default) plays on a set started off its render.
    let mut h = Harness::new("prepared-start");
    let ids = h.tracks(&["A"]);
    let taken = fades_engine::prepare::taken();
    h.app.load_from_library(0, ids[0]);
    h.until("deck A loads", |app| {
        app.decks[0].track_id() == Some(ids[0]) && !app.decks[0].is_busy()
    });
    h.press(Action::PlayPause { deck: 0 });
    h.until_engine("deck A plays", |s| s.decks[0].playing);
    for _ in 0..4 {
        h.frame();
    }
    assert!(
        fades_engine::prepare::taken() > taken,
        "a prepared start taken"
    );
}
