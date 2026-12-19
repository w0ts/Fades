//! Bar one through the whole app: a track just analysed, and a loaded one
//! that still has the grid of its analysis, gets its bars numbered from the
//! beat model; its tempo and its beats stay. Grids the user placed, locked
//! tracks and tracks whose downbeats do not agree keep theirs.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use fades_formats::tempo::TempoMap;
use fades_library::{AnalysisUpdate, Library};

use super::Harness;
use super::beat_grids::{long_track, stored};
use crate::beat_grid_queue::{BeatGridQueue, Run, What};

/// A stand-in for the model: bar one is one beat later than in the grid.
const ONE_BEAT_LATER: Run = |job, _, _| {
    assert_eq!(job.what, What::BarOne, "nothing else runs on its own");
    Ok(job.today.as_ref().map(later))
};

/// `map` with its bar one a beat later.
fn later(map: &TempoMap) -> TempoMap {
    TempoMap::constant(map.bpm(), map.first_bar_s() + 60.0 / map.bpm()).unwrap()
}

/// The grid the tracks of these tests were imported with.
fn imported() -> TempoMap {
    TempoMap::constant(120.0, 0.1).unwrap()
}

fn library(h: &mut Harness) -> &mut Library {
    h.app.browser.library().unwrap()
}

/// A track with the grid an analysis gave it, the model "there" and run by
/// `run`.
fn ready(h: &mut Harness, name: &str, run: Run) -> i64 {
    let id = long_track(h, name);
    ready_as(h, id, run)
}

/// [`ready`] with the track `id`.
fn ready_as(h: &mut Harness, id: i64, run: Run) -> i64 {
    *h.app.browser.beat_grids_mut() = BeatGridQueue::with_run(run);
    h.app.beat_model = || Some(PathBuf::from("/models/beats.onnx"));
    let grid = AnalysisUpdate {
        bpm: Some(120.0),
        grid_anchor_s: Some(0.1),
        ..AnalysisUpdate::default()
    };
    library(h).save_analysis(id, &grid).unwrap();
    h.app.browser.refresh_track(id);
    h.frame();
    id
}

/// Loads `id` on deck A and lets the app work for a while.
fn load_and_wait(h: &mut Harness, id: i64) {
    h.app.load_from_library(0, id);
    h.until("the deck has the track", |app| {
        app.view(0).track_id() == Some(id) && !app.view(0).is_busy()
    });
    for _ in 0..40 {
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_loaded_track_with_its_import_grid_gets_its_bar_one_and_keeps_the_grid_it_had() {
    let mut h = Harness::new("bar-one-load");
    let id = ready(&mut h, "Loaded", ONE_BEAT_LATER);
    assert_eq!(stored(&mut h, id), None, "not before it is loaded");
    h.app.load_from_library(0, id);
    let moved = later(&imported());
    h.until_grid(0, "deck A plays the moved bar lines", |g| {
        g.map().is_some_and(|m| **m == moved)
    });
    assert_eq!(stored(&mut h, id), Some(moved.clone()));
    let versions = library(&mut h).grid_versions(id).unwrap().unwrap();
    assert_eq!(versions.previous, imported(), "to go back to");
    load_and_wait(&mut h, id);
    assert_eq!(stored(&mut h, id), Some(moved), "once only");
}

#[test]
fn a_track_just_analysed_gets_its_bar_one_without_being_loaded() {
    let mut h = Harness::new("bar-one-import");
    // Short: the real analysis runs on it, unoptimised.
    let file = super::click_wav(&h.dir, "Imported", 120, 10);
    let id = h.app.browser.add_files(std::slice::from_ref(&file))[0];
    ready_as(&mut h, id, ONE_BEAT_LATER);
    h.app.browser.reanalyse_grid(id, true);
    h.until("analysed, then bar one found", |app| {
        app.browser
            .library_track(id)
            .is_some_and(|t| t.grid_map.is_some())
    });
    let versions = library(&mut h).grid_versions(id).unwrap().unwrap();
    assert_eq!(versions.analysed, later(&versions.previous));
}

#[test]
fn the_sections_are_found_again_on_the_moved_bar_lines() {
    let mut h = Harness::new("bar-one-sections");
    let id = ready(&mut h, "Sections", ONE_BEAT_LATER);
    h.app.load_from_library(0, id);
    let moved = later(&imported());
    let start = std::time::Instant::now();
    loop {
        let found = library(&mut h).automatic_cues(id).unwrap();
        if found.is_some_and(|f| crate::automatic_cues::fresh(&f, &moved)) {
            break;
        }
        assert!(start.elapsed() < super::WAIT, "the sections did not follow");
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

static LOOKS: AtomicUsize = AtomicUsize::new(0);

#[test]
fn downbeats_that_do_not_agree_leave_the_grid_and_are_not_asked_again() {
    let mut h = Harness::new("bar-one-unsure");
    let id = ready(&mut h, "Unsure", |_, _, _| {
        LOOKS.fetch_add(1, Ordering::SeqCst);
        Ok(None)
    });
    load_and_wait(&mut h, id);
    h.until("looked at", |app| {
        app.browser
            .library_track(id)
            .is_some_and(|t| t.grid_map.is_some())
    });
    assert_eq!(stored(&mut h, id), Some(imported()), "the same grid");
    let versions = library(&mut h).grid_versions(id).unwrap();
    assert_eq!(versions, None, "nothing to go back to");
    load_and_wait(&mut h, id);
    assert_eq!(LOOKS.load(Ordering::SeqCst), 1);
}

#[test]
fn a_placed_grid_and_a_locked_track_are_left_alone() {
    let mut h = Harness::new("bar-one-left");
    let placed = TempoMap::constant(121.0, 0.2).unwrap();
    let id = ready(&mut h, "Placed", ONE_BEAT_LATER);
    library(&mut h).save_grid_map(id, &placed).unwrap();
    h.app.browser.refresh_track(id);
    load_and_wait(&mut h, id);
    assert_eq!(stored(&mut h, id), Some(placed));
    let locked = ready(&mut h, "Locked", ONE_BEAT_LATER);
    library(&mut h).set_locked(&[locked], true).unwrap();
    h.app.browser.refresh_track(locked);
    load_and_wait(&mut h, locked);
    assert_eq!(stored(&mut h, locked), None);
}

#[test]
fn a_grid_the_user_places_meanwhile_stays() {
    let mut h = Harness::new("bar-one-meanwhile");
    let id = ready(&mut h, "Meanwhile", ONE_BEAT_LATER);
    h.app.browser.hold_background(true);
    load_and_wait(&mut h, id);
    let placed = TempoMap::constant(121.0, 0.2).unwrap();
    assert!(h.app.write_grid(id, &placed));
    h.app.browser.hold_background(false);
    for _ in 0..60 {
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(stored(&mut h, id), Some(placed));
}

#[test]
fn without_the_model_nothing_happens_and_nothing_is_asked() {
    let mut h = Harness::new("bar-one-no-model");
    let id = ready(&mut h, "Nothing", ONE_BEAT_LATER);
    h.app.beat_model = || None;
    h.frame();
    load_and_wait(&mut h, id);
    assert_eq!(stored(&mut h, id), None);
    assert!(!h.app.browser.beat_model_asked());
}

#[test]
fn an_earlier_versions_analysed_grid_is_looked_at_once_and_an_edited_one_never() {
    let mut h = Harness::new("bar-one-analysed");
    let id = ready(&mut h, "Analysed", |job, _, _| {
        assert_eq!(job.before, Some(imported()), "the bars it had first");
        Ok(job.today.as_ref().map(later))
    });
    let analysed = TempoMap::constant(120.0, 1.1).unwrap();
    let lib = library(&mut h);
    lib.save_analysed_grid(id, &analysed).unwrap();
    lib.unsettle_grids().unwrap();
    h.app.browser.refresh_track(id);
    load_and_wait(&mut h, id);
    let moved = later(&analysed);
    h.until("its bar lines moved", |app| {
        app.browser
            .library_track(id)
            .is_some_and(|t| t.grid_map.as_ref() == Some(&moved))
    });
    let versions = library(&mut h).grid_versions(id).unwrap().unwrap();
    assert_eq!(versions.previous, imported(), "still to go back to");
    load_and_wait(&mut h, id);
    assert_eq!(stored(&mut h, id), Some(moved), "once only");

    library(&mut h).unsettle_grids().unwrap();
    let edited = TempoMap::constant(121.0, 0.3).unwrap();
    assert!(h.app.write_grid(id, &edited));
    load_and_wait(&mut h, id);
    assert_eq!(stored(&mut h, id), Some(edited));
}

#[test]
fn a_grid_found_half_a_beat_off_waits_for_the_playing_deck_to_stop() {
    let mut h = Harness::new("bar-one-playing");
    let id = ready(&mut h, "Playing", |job, _, _| {
        let half = |map: &TempoMap| TempoMap::constant(map.bpm(), 0.35).unwrap();
        Ok(job.today.as_ref().map(half))
    });
    h.app.browser.hold_background(true);
    load_and_wait(&mut h, id);
    let deck = |command| fades_engine::Command::Deck(0, command);
    h.app.outbox.push(deck(fades_engine::DeckCommand::Play));
    h.app.flush();
    h.until_engine("it plays", |s| s.decks[0].playing);
    h.app.browser.hold_background(false);
    let moved = TempoMap::constant(120.0, 0.35).unwrap();
    h.until("found and stored", |app| {
        app.browser
            .library_track(id)
            .is_some_and(|t| t.grid_map.as_ref() == Some(&moved))
    });
    for _ in 0..20 {
        h.frame();
    }
    let state = h.app.engine_state();
    let shown = h
        .app
        .view(0)
        .grid(&state.decks[0])
        .and_then(fades_engine::Grid::to_map);
    assert_eq!(shown, Some(imported()), "not under a playing deck");
    h.app.outbox.push(deck(fades_engine::DeckCommand::Pause));
    h.app.flush();
    h.until_grid(0, "once it stops", |g| {
        g.map().is_some_and(|m| **m == moved)
    });
}

/// The job that looked at the track: was its grid Fades' own?
static OWN: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(Vec::new());

#[test]
fn a_grid_brought_over_from_another_program_is_told_from_an_analysed_one() {
    const NOTES: Run = |job, _, _| {
        OWN.lock().unwrap().push(job.own);
        Ok(None)
    };
    let mut h = Harness::new("bar-one-brought");
    let analysed = ready(&mut h, "Analysed here", NOTES);
    load_and_wait(&mut h, analysed);
    h.until("the first looked at", |_| OWN.lock().unwrap().len() == 1);

    let brought = long_track(&mut h, "Brought over");
    let path = h.app.browser.library_track(brought).unwrap().path.clone();
    let theirs = fades_library::external::ExternalTrack {
        path,
        bpm: Some(120.0),
        grid: Some(fades_library::external::Grid {
            bpm: 120.0,
            anchor_s: 0.1,
            markers_s: vec![0.1],
        }),
        ..Default::default()
    };
    let id = library(&mut h).import_external_track(&theirs).unwrap();
    assert_eq!(id, brought);
    h.app.browser.refresh_track(id);
    load_and_wait(&mut h, id);
    h.until("the second looked at", |_| OWN.lock().unwrap().len() == 2);
    assert_eq!(*OWN.lock().unwrap(), [true, false]);
}

#[test]
fn a_corrected_tempo_is_named_as_one() {
    let mut h = Harness::new("bar-one-tempo");
    let id = ready(&mut h, "Across", |_, _, _| {
        Ok(TempoMap::constant(90.0, 0.1))
    });
    load_and_wait(&mut h, id);
    h.until("stored", |app| {
        app.browser
            .library_track(id)
            .is_some_and(|t| t.grid_map.is_some())
    });
    assert_eq!(stored(&mut h, id), TempoMap::constant(90.0, 0.1));
    let said = |h: &Harness, text: &str| {
        let mut entries = h.app.browser.activity.entries();
        entries.any(|e| e.text.starts_with(text))
    };
    assert!(said(&h, "Tempo corrected:"));
    assert!(!said(&h, "Bar lines moved:"));
    let versions = library(&mut h).grid_versions(id).unwrap().unwrap();
    assert_eq!(versions.previous, imported(), "to go back to");
}
