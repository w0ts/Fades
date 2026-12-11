//! Tap tempo works the onsets out itself, and the library is slimmed while
//! the app is quiet.

use std::time::{Duration, Instant};

use super::{Harness, RATE, write_wav};
use crate::browser::Browser;

/// A click twice a second: 120 BPM.
fn clicks() -> Vec<i16> {
    (0..RATE as usize * 20)
        .flat_map(|i| {
            let s = if i % (RATE as usize / 2) < 200 {
                12_000
            } else {
                0
            };
            [s, s]
        })
        .collect()
}

#[test]
fn tapping_the_beat_fits_a_grid_to_onsets_worked_out_then() {
    let mut h = Harness::new("tap-onsets");
    let file = write_wav(&h.dir, "clicks.wav", &clicks());
    let id = h.app.browser.add_files(&[file])[0];
    let wrong = fades_library::AnalysisUpdate {
        bpm: Some(100.0),
        grid_anchor_s: Some(0.0),
        ..fades_library::AnalysisUpdate::default()
    };
    let lib = h.app.browser.library().expect("library");
    lib.save_analysis(id, &wrong).expect("analysis");
    h.app.load_from_library(0, id);
    h.until("the deck loads", |app| {
        app.decks[0].track_id() == Some(id) && !app.decks[0].is_busy()
    });
    h.until_grid(0, "the stored grid", |_| true);
    for position_s in [0.5, 1.0, 1.5, 2.0] {
        let mut state = h.app.engine_state().decks[0];
        state.position_s = position_s;
        state.tempo = 1.0;
        h.app.beat_tap(0, &state);
    }
    let start = Instant::now();
    loop {
        h.frame();
        let lib = h.app.browser.library().expect("library");
        let bpm = lib.track(id).expect("query").and_then(|t| t.bpm);
        if bpm.is_some_and(|bpm| (bpm - 120.0).abs() < 0.5) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{bpm:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_quiet_app_empties_the_stored_transients() {
    let mut h = Harness::new("library-slim");
    let path = h.dir.join("slim.sqlite");
    h.app.browser = Browser::in_file(&path);
    let lib = h.app.browser.library().expect("library");
    lib.sync_connection()
        .execute_batch(
            "INSERT INTO tracks (id, path) VALUES (1, '/m/a.mp3');
             INSERT INTO transients (track_id, data) VALUES (1, x'00');",
        )
        .expect("fill");
    h.frame();
    h.app.idle.skew += Duration::from_secs(11);
    let left = |app: &crate::App| {
        rusqlite::Connection::open(&path)
            .and_then(|c| {
                c.query_row("SELECT COUNT(*) FROM transients", [], |r| {
                    r.get::<_, i64>(0)
                })
            })
            .ok()
            .filter(|_| app.compaction_over())
    };
    let start = Instant::now();
    while left(&h.app) != Some(0) {
        assert!(start.elapsed() < Duration::from_secs(20), "not slimmed");
        h.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}
