//! The beat grid analysis through the whole app: off out of the box; when
//! on, the tracks asked for from the menu get their grid, nothing else is
//! analysed on its own, and the Track Editor goes between a track's
//! analysed grid and the one it had.

use std::path::PathBuf;

use fades_formats::tempo::TempoMap;

use super::Harness;
use crate::beat_grid_queue::BeatGridQueue;
use crate::features::Feature;

/// What the model's grid is, in this test: 124 BPM from 0.25 s.
fn model_grid() -> TempoMap {
    TempoMap::constant(124.0, 0.25).unwrap()
}

fn analysed(h: &mut Harness, id: i64) {
    let grid = fades_library::AnalysisUpdate {
        bpm: Some(120.0),
        grid_anchor_s: Some(0.0),
        ..fades_library::AnalysisUpdate::default()
    };
    h.app
        .browser
        .library()
        .unwrap()
        .save_analysis(id, &grid)
        .unwrap();
    h.app.browser.refresh_track(id);
}

pub(super) fn stored(h: &mut Harness, id: i64) -> Option<TempoMap> {
    h.app
        .browser
        .library()
        .unwrap()
        .track(id)
        .unwrap()
        .unwrap()
        .grid_map
}

/// Switches the feature on, as its switch in Preferences does.
pub(super) fn switch_on(h: &mut Harness) {
    h.app.settings.features = h.app.settings.features.with(Feature::BeatGrids, true);
}

#[test]
fn nothing_is_analysed_on_its_own_and_the_menu_does_nothing_while_off() {
    let mut h = Harness::new("beat-grids");
    assert!(
        !h.app.settings.features.on(Feature::BeatGrids),
        "off out of the box"
    );
    let ids = h.tracks(&["A", "B"]);
    for &id in &ids {
        analysed(&mut h, id);
    }
    *h.app.browser.beat_grids_mut() = BeatGridQueue::with_run(|_, _, _| Ok(Some(model_grid())));
    h.app.beat_model = || Some(PathBuf::from("/models/beats.onnx"));
    h.frame();
    h.app.browser.analyse_beat_grids(&[ids[0]]);
    for _ in 0..20 {
        h.frame();
    }
    assert_eq!(
        stored(&mut h, ids[0]),
        None,
        "off: the menu action does nothing"
    );

    switch_on(&mut h);
    for _ in 0..20 {
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(h.app.browser.beat_grids_mut().ready());
    assert_eq!(stored(&mut h, ids[0]), None, "on: still nothing on its own");
    assert_eq!(stored(&mut h, ids[1]), None);
    h.app.browser.analyse_beat_grids(&[ids[0]]);
    for _ in 0..400 {
        if stored(&mut h, ids[0]).is_some() {
            break;
        }
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(stored(&mut h, ids[0]), Some(model_grid()), "asked for");
    assert_eq!(stored(&mut h, ids[1]), None, "the other is left alone");
}

#[test]
fn without_the_model_the_menu_action_asks_to_download_it() {
    let mut h = Harness::new("beat-grids-ask");
    switch_on(&mut h);
    h.app.beat_model = || None;
    let id = h.tracks(&["A"])[0];
    h.frame();
    h.app.browser.analyse_beat_grids(&[id]);
    assert!(h.app.browser.beat_model_asked(), "the question");
    let ctx = eframe::egui::Context::default();
    h.app
        .browser
        .answer_beat_model(crate::toolkit::popup::Answer::Cancel, &ctx);
    assert!(!h.app.browser.beat_model_asked());
    h.frame();
    assert_eq!(stored(&mut h, id), None);
}

/// 120 BPM up to 16 s (beat 32), a bar joining, then 90 BPM: a grid with a
/// tempo jump, as the analysis gives one.
pub(super) fn jumping_grid() -> TempoMap {
    use fades_formats::tempo::Anchor;
    let pin = |time_s, beat| Anchor { time_s, beat };
    TempoMap::new(
        vec![
            pin(0.0, 0),
            pin(16.0, 32),
            pin(18.0, 36),
            pin(18.0 + 64.0 * 60.0 / 90.0, 100),
        ],
        120.0,
    )
    .unwrap()
}

/// A 40 s track of clicks in the library.
pub(super) fn long_track(h: &mut Harness, name: &str) -> i64 {
    let file = super::click_wav(&h.dir, name, 120, 40);
    h.app.browser.add_files(std::slice::from_ref(&file))[0]
}

fn seek(h: &mut Harness, deck: usize, seconds: f64) {
    h.app.outbox.push(fades_engine::Command::Deck(
        deck,
        fades_engine::DeckCommand::Seek { seconds },
    ));
    h.app.flush();
    h.until_engine("the deck moves there", |s| {
        (s.decks[deck].position_s - seconds).abs() < 0.5
    });
}

#[test]
fn a_grid_with_a_tempo_jump_plays_and_shows_the_tempo_where_the_playhead_is() {
    let mut h = Harness::new("beat-grids-jump");
    let id = long_track(&mut h, "Jump");
    h.app
        .browser
        .library()
        .unwrap()
        .save_grid_map(id, &jumping_grid())
        .unwrap();
    h.app.load_from_library(0, id);
    h.until_grid(0, "deck A plays the grid with the jump", |g| {
        g.map().is_some_and(|m| **m == jumping_grid())
    });
    let jumps = crate::tempo_jumps::jumps(&jumping_grid());
    assert_eq!(jumps.len(), 1);
    assert!((jumps[0].time_s - 18.0).abs() < 1e-9 && (jumps[0].bpm - 90.0).abs() < 1e-9);
    for (at, bpm) in [(8.0, 120.0), (30.0, 90.0)] {
        seek(&mut h, 0, at);
        h.until_engine("the deck counts the tempo there", |s| {
            s.decks[0]
                .grid
                .is_some_and(|g| (g.local_bpm - bpm).abs() < 0.01)
        });
        h.frame();
        let state = h.app.engine_state().decks[0];
        // The readout of the track's tempo reads the same grid.
        let shown = h
            .app
            .view(0)
            .grid(&state)
            .map(|g| g.local_bpm(state.position_s));
        assert!(
            shown.is_some_and(|b| (b - bpm).abs() < 0.01),
            "{shown:?} at {at}"
        );
    }
    // Near the jump, the waveform marks it with the new tempo.
    seek(&mut h, 0, 18.5);
    let shapes = super::cues::frame_with(&mut h, Vec::new());
    let marks = super::cues::texts(&shapes)
        .into_iter()
        .filter(|(text, _)| text == "90.0")
        .count();
    assert!(marks >= 1, "the jump is marked");
}

#[test]
fn analyse_beat_grid_replaces_a_track_s_grid_and_the_editor_goes_back_and_forth_with_undo() {
    let mut h = Harness::new("beat-grids-asked");
    switch_on(&mut h);
    let id = long_track(&mut h, "Asked");
    let placed = TempoMap::constant(121.0, 0.1).unwrap();
    h.app
        .browser
        .library()
        .unwrap()
        .save_grid_map(id, &placed)
        .unwrap();
    h.app.browser.refresh_track(id);
    *h.app.browser.beat_grids_mut() = BeatGridQueue::with_run(|_, _, _| Ok(Some(jumping_grid())));
    h.app.beat_model = || Some(PathBuf::from("/models/beats.onnx"));
    h.frame();
    h.app.browser.analyse_beat_grids(&[id]);
    for _ in 0..400 {
        if stored(&mut h, id) == Some(jumping_grid()) {
            break;
        }
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        stored(&mut h, id),
        Some(jumping_grid()),
        "a placed grid is replaced when asked"
    );
    let versions = h
        .app
        .browser
        .library()
        .unwrap()
        .grid_versions(id)
        .unwrap()
        .unwrap();
    assert_eq!(versions.previous, placed);

    super::track_editor::open_in_editor(&mut h, id);
    let current = stored(&mut h, id);
    let (label, previous) =
        crate::track_editor::rules::grid_switch(Some(&versions), current.as_ref()).unwrap();
    assert_eq!(label, "Use previous grid");
    h.app.editor_act(crate::track_editor::Act::Commit(previous));
    assert_eq!(stored(&mut h, id), Some(placed.clone()));
    let (label, analysed) =
        crate::track_editor::rules::grid_switch(Some(&versions), Some(&placed)).unwrap();
    assert_eq!(label, "Use analysed grid");
    h.app.undo();
    assert_eq!(
        stored(&mut h, id),
        Some(jumping_grid()),
        "one undo step back"
    );
    h.app.editor_act(crate::track_editor::Act::Commit(analysed));
    assert_eq!(stored(&mut h, id), Some(jumping_grid()));
}

#[test]
fn the_feature_switch_reaches_the_analysis() {
    let mut h = Harness::new("beat-grids-switch");
    h.app.beat_model = || Some(PathBuf::from("/models/beats.onnx"));
    h.frame();
    assert!(!h.app.browser.beat_grids_mut().ready(), "off");
    switch_on(&mut h);
    h.frame();
    assert!(h.app.browser.beat_grids_mut().ready(), "on, with the model");
    h.app.beat_model = || None;
    h.frame();
    assert!(!h.app.browser.beat_grids_mut().ready(), "no model");
}

#[test]
fn an_analysed_grid_reaches_the_deck_and_the_editor_already_holding_the_track() {
    let mut h = Harness::new("beat-grids-refresh");
    let id = long_track(&mut h, "Shown");
    // Its grid from the tempo analysis: a tempo and a first beat, no map.
    let placed = TempoMap::constant(82.664, 0.007).unwrap();
    let grid = fades_library::AnalysisUpdate {
        bpm: Some(82.664),
        grid_anchor_s: Some(0.007),
        ..fades_library::AnalysisUpdate::default()
    };
    h.app
        .browser
        .library()
        .unwrap()
        .save_analysis(id, &grid)
        .unwrap();
    h.app.browser.refresh_track(id);
    h.app.load_from_library(0, id);
    h.until_grid(0, "deck A plays the placed grid", |g| {
        g.to_map().is_some_and(|m| m == placed)
    });
    super::track_editor::open_in_editor(&mut h, id);
    switch_on(&mut h);
    *h.app.browser.beat_grids_mut() = BeatGridQueue::with_run(|_, _, _| Ok(Some(jumping_grid())));
    h.app.beat_model = || Some(PathBuf::from("/models/beats.onnx"));
    h.frame();
    h.app.browser.analyse_beat_grids(&[id]);
    for deck in [0, fades_engine::EDITOR] {
        h.until_grid(deck, "the deck takes the analysed grid", |g| {
            g.map().is_some_and(|m| **m == jumping_grid())
        });
    }
    // The decks hold it as the track's stored map: a cue edit, which gives
    // the deck its grid again, keeps it as it is.
    let state = h.app.engine_state();
    for deck in [0, fades_engine::EDITOR] {
        let view = h.app.view(deck);
        let grid = view.grid(&state.decks[deck]).unwrap();
        assert_eq!(
            view.flex(grid).to_map(),
            Some(jumping_grid()),
            "deck {deck}"
        );
    }
}
