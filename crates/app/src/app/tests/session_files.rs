//! A file dropped on a deck is analysed and separated like a track, kept
//! for the session, and leaves nothing once the app closes.

use std::path::{Path, PathBuf};

use fades_control::Action;

use super::{Harness, RATE, click_wav, silent_wav, stand_in_stems};
use crate::grid_edit::GridEdit;
use crate::session_files::SessionFiles;

/// The folder the sessions keep theirs in.
fn root(h: &Harness) -> PathBuf {
    h.dir.join("session-files")
}

fn harness(name: &str) -> Harness {
    let mut h = Harness::new(name);
    h.app.session_files = SessionFiles::start(root(&h));
    h.app.browser.decline_stem_model();
    h
}

fn drop_file(h: &mut Harness, deck: usize, file: &Path) {
    h.app.load_dropped_file(deck, file.to_path_buf());
    h.until("the deck is done with the file", |app| {
        !app.decks[deck].is_busy() && app.decks[deck].guest().is_some()
    });
    h.until_engine("the engine has it", |s| s.decks[deck].loaded);
}

fn library_rows(h: &mut Harness) -> usize {
    h.app.browser.library().unwrap().tracks().unwrap().len()
}

fn stems_of(h: &Harness, deck: usize) -> PathBuf {
    h.app
        .guest_stem_place(deck)
        .expect("a place for its stems")
        .2
}

#[test]
fn a_dropped_file_shows_its_tags_and_its_analysis_stays_for_the_session() {
    let mut h = harness("session-analysis");
    let file = click_wav(&h.dir, "bounce 3", 120, 12);
    let tags = fades_library::TrackRow {
        title: "New Song".into(),
        artist: "Sam".into(),
        ..fades_library::TrackRow::default()
    };
    let notation = fades_formats::nml::KeyNotation::default();
    fades_library::tags::write(&file, &tags, notation).unwrap();
    drop_file(&mut h, 0, &file);
    let names = |h: &Harness, deck: usize| {
        let (title, artist, _) = h.app.decks[deck].loaded_names().unwrap();
        (title.to_owned(), artist.to_owned())
    };
    assert_eq!(names(&h, 0), ("New Song".into(), "Sam".into()));
    h.until_grid(0, "the grid is found", |g| (g.bpm() - 120.0).abs() < 0.5);
    assert!(h.app.decks[0].lufs().is_some());

    // Cues and grid edits are kept too.
    h.app.edit_grid_at(0, GridEdit::SetBpm(60.0), 0.0);
    h.press(Action::Hotcue { deck: 0, slot: 2 });
    h.until("the hot cue is set", |app| {
        app.decks[0].cues().unwrap().hotcues()[2].is_some()
    });

    // Another track, then the file again: nothing is analysed anew.
    let other = h.tracks(&["Other"])[0];
    h.app.load_from_library(0, other);
    h.until("deck A left it", |app| {
        app.decks[0].track_id() == Some(other) && !app.decks[0].is_busy()
    });
    let mut analysed = false;
    h.app.load_dropped_file(0, file.clone());
    while h.app.decks[0].is_busy() {
        h.frame();
        analysed |= h.app.decks[0].is_analysing();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(!analysed, "its analysis is known");
    h.until_grid(0, "the edited grid is back", |g| {
        (g.bpm() - 60.0).abs() < 0.01
    });
    assert!(h.app.decks[0].cues().unwrap().hotcues()[2].is_some());
    assert_eq!(names(&h, 0), ("New Song".into(), "Sam".into()));

    // From deck to deck as well.
    h.app.load_from_deck(1, 0);
    h.until("deck B has it", |app| {
        app.decks[1].guest().is_some() && !app.decks[1].is_busy()
    });
    h.until_grid(1, "with the same grid", |g| (g.bpm() - 60.0).abs() < 0.01);
    assert!(h.app.decks[1].cues().unwrap().hotcues()[2].is_some());
    assert_eq!(library_rows(&mut h), 1, "the other track only");
    let deck_file = h.app.decks[1].loaded_names().unwrap().2.to_path_buf();
    assert_eq!(deck_file, file);
}

#[test]
fn analysis_on_load_switched_off_holds_for_a_dropped_file() {
    let mut h = harness("session-no-analysis");
    h.app.settings.auto_analyze_on_load = false;
    let file = click_wav(&h.dir, "clicks", 120, 6);
    drop_file(&mut h, 0, &file);
    assert!(h.grid(0).is_none() && h.app.decks[0].lufs().is_none());
}

#[test]
fn a_dropped_file_asks_for_its_stems_and_plays_them_at_its_next_drop() {
    if !fades_separate::supported() {
        return;
    }
    let mut h = harness("session-stems");
    stand_in_stems(&mut h);
    let file = silent_wav(&h.dir, "Loose");
    drop_file(&mut h, 0, &file);
    h.until("its separation starts", |app| {
        app.decks[0].growing().is_some()
    });
    let stems = stems_of(&h, 0);
    assert!(stems.starts_with(root(&h)), "in the session's folder");
    let job = h.app.guest_stem_place(0).unwrap().0;
    assert!(job < 0, "never a collection track");

    // The separation ends (the stand-in model cannot run it live).
    h.until("no separation runs", |app| {
        app.browser.stem_jobs().is_idle() && !app.browser.stem_jobs().has_track(job)
    });
    crate::stems::write_stale(&stems, RATE as usize);
    for deck in [1, 0] {
        drop_file(&mut h, deck, &file);
        h.until_engine("it plays the stems made before", |s| s.decks[deck].stems);
        assert!(h.app.decks[deck].growing().is_none(), "nothing to separate");
        assert_eq!(stems_of(&h, deck), stems);
    }
    assert_eq!(library_rows(&mut h), 0);

    let folder = root(&h);
    let Harness { app, dir, .. } = h;
    drop(app);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0, "all gone");
    assert!(file.is_file(), "the dropped file stays");
    drop(dir);
}

#[test]
fn realtime_stems_switched_off_hold_for_a_dropped_file() {
    let mut h = harness("session-stems-off");
    stand_in_stems(&mut h);
    h.app.settings.realtime_stems = false;
    let file = silent_wav(&h.dir, "Loose");
    drop_file(&mut h, 0, &file);
    for _ in 0..5 {
        h.frame();
    }
    assert!(h.app.decks[0].growing().is_none());
}

#[test]
fn a_dropped_file_joins_no_history_and_opens_no_track_editor() {
    let mut h = harness("session-history");
    let file = silent_wav(&h.dir, "Loose");
    drop_file(&mut h, 0, &file);
    h.app.settings.played_state_delay = 0.0;
    let mut state = fades_engine::EngineState::default();
    state.decks[0].playing = true;
    state.mixer.channels[0].fader = 1.0;
    for _ in 0..3 {
        h.app.track_played_state(&state);
    }
    let lib = h.app.browser.library().unwrap();
    assert_eq!(lib.history_sessions().unwrap().len(), 0);
    h.app.edit_deck_in_track_editor(0);
    assert!(!h.app.browser.editor_page_open());
    h.frame();
    assert_eq!(library_rows(&mut h), 0);
}

#[test]
fn a_dropped_file_asks_for_the_missing_stem_model_as_a_track_does() {
    if !fades_separate::supported() {
        return;
    }
    let mut h = Harness::new("session-model");
    let asks = |h: &mut Harness| {
        let shapes = super::cues::frame_with(h, Vec::new());
        let whole = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, h.screen);
        !super::cues::text_at(&shapes, "Generate Stems", whole).is_empty()
    };
    let file = silent_wav(&h.dir, "Loose");
    h.app.settings.realtime_stems = false;
    drop_file(&mut h, 0, &file);
    assert!(!asks(&mut h), "realtime stems are off");
    h.app.settings.realtime_stems = true;
    drop_file(&mut h, 0, &file);
    assert!(asks(&mut h));
}
