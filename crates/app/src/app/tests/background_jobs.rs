//! Every background job has a bar in the status row, whatever page is open:
//! the analysis, the beat grids, "Analyse harder" waiting for its stems, the
//! section detection, the measures, the rescan, the stems. A bar shows while
//! its queue waits (held asleep) and goes once the work is done; Stop empties
//! its queue. A loaded deck takes the new key and loudness a re-analysis or a
//! rescan stores, without a reload, while it plays on.

use std::path::PathBuf;

use fades_formats::nml::MusicalKey;
use fades_formats::tempo::TempoMap;

use super::Harness;
use super::beat_grids::long_track;
use super::layout::{frame_with_texts, themed};
use crate::background_jobs::JobKind;
use crate::beat_grid_queue::BeatGridQueue;

/// The kinds of the jobs running now.
fn kinds(h: &Harness) -> Vec<JobKind> {
    h.app
        .browser
        .background_jobs()
        .iter()
        .map(|j| j.kind)
        .collect()
}

/// Tracks with a grid, the beat model "there" (a stand-in that keeps each
/// track's grid), after a first frame. The background is held from the
/// start: the frame asks for the new tracks' measures on its own, and a
/// worker let go before the hold may already be measuring one (which a
/// stop lets finish).
fn ready(h: &mut Harness, names: &[&str]) -> Vec<i64> {
    h.app.browser.hold_background(true);
    *h.app.browser.beat_grids_mut() = BeatGridQueue::with_run(|_, _, _| Ok(None));
    h.app.beat_model = || Some(PathBuf::from("/models/beats.onnx"));
    let ids = h.tracks(names);
    let grid = TempoMap::constant(120.0, 0.0).unwrap();
    for &id in &ids {
        h.app
            .browser
            .library()
            .unwrap()
            .save_grid_map(id, &grid)
            .unwrap();
        h.app.browser.refresh_track(id);
    }
    h.frame();
    ids
}

/// Starts every queue on `ids` while the background is held.
fn queue_all(h: &mut Harness, ids: &[i64]) {
    h.app.browser.hold_background(true);
    h.app.browser.reanalyse_replaced(ids);
    h.app.browser.analyse_beat_grids(ids);
    h.app.browser.look_for_sections(ids);
    h.app.browser.rescan_tracks(ids);
    h.app.browser.measure_first(ids);
    h.frame();
}

const QUEUES: [JobKind; 5] = [
    JobKind::Analysis,
    JobKind::BeatGrids,
    JobKind::Sections,
    JobKind::Rescan,
    JobKind::Measures,
];

#[test]
fn each_queue_shows_a_bar_while_it_waits_and_none_once_finished() {
    let mut h = Harness::new("jobs-bars");
    let ids = ready(&mut h, &["A", "B"]);
    queue_all(&mut h, &ids);
    let shown = kinds(&h);
    for kind in QUEUES {
        assert!(shown.contains(&kind), "{kind:?} shows: {shown:?}");
    }
    let jobs = h.app.browser.background_jobs();
    let analysis = jobs.iter().find(|j| j.kind == JobKind::Analysis).unwrap();
    assert_eq!((analysis.done, analysis.total), (0, Some(2)));
    assert!(analysis.stoppable);
    h.app.browser.hold_background(false);
    h.until("every queue is done", |app| {
        let left: Vec<JobKind> = app
            .browser
            .background_jobs()
            .iter()
            .map(|j| j.kind)
            .collect();
        QUEUES.iter().all(|k| !left.contains(k))
    });
}

#[test]
fn stop_empties_each_queue() {
    let mut h = Harness::new("jobs-stop");
    let ids = ready(&mut h, &["A", "B"]);
    queue_all(&mut h, &ids);
    for kind in QUEUES {
        assert!(kinds(&h).contains(&kind), "{kind:?} runs");
        h.app.browser.stop_job(kind);
        assert!(!kinds(&h).contains(&kind), "{kind:?} stopped");
    }
    h.app.browser.hold_background(false);
    for _ in 0..20 {
        h.frame();
    }
    let left = kinds(&h);
    for kind in QUEUES {
        assert!(!left.contains(&kind), "{kind:?} does not come back");
    }
    assert!(
        h.app
            .browser
            .library_track(ids[0])
            .is_some_and(|t| !t.analyzed),
        "the stopped analysis never ran"
    );
}

/// Two tracks come while the app runs, as a sync brings them: the one that
/// brought its measures is left alone, the other is measured.
#[test]
fn a_track_that_arrives_with_its_measures_is_not_measured_again() {
    let mut h = Harness::new("jobs-arrived");
    let here = ready(&mut h, &["Here"])[0];
    h.app.browser.hold_background(false);
    // The app has looked once at which tracks have their measures.
    let measured = |h: &mut Harness| {
        let lib = h.app.browser.library().unwrap();
        lib.measured(crate::matching::SIGNAL)
            .unwrap()
            .contains(&here)
    };
    let start = std::time::Instant::now();
    while !measured(&mut h) || !h.app.browser.background_jobs().is_empty() {
        assert!(start.elapsed() < super::WAIT, "what was here is measured");
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.app.browser.hold_background(true);
    let arrive = |h: &mut Harness, name: &str, measured: bool| {
        let path = super::silent_wav(&h.dir, name);
        let facts = fades_library::FileFacts::default();
        let lib = h.app.browser.library().unwrap();
        let id = lib.add_read_files(vec![(path, facts)]).unwrap()[0].unwrap();
        if measured {
            lib.save_measures(id, crate::matching::SIGNAL, &[("loudness", 0.5)])
                .unwrap();
        }
        h.app.browser.refresh();
        h.frame();
        h.frame();
    };
    arrive(&mut h, "With", true);
    assert!(!kinds(&h).contains(&JobKind::Measures), "it has them");
    arrive(&mut h, "Without", false);
    let jobs = h.app.browser.background_jobs();
    let measures = jobs.iter().find(|j| j.kind == JobKind::Measures);
    assert_eq!(measures.and_then(|j| j.total), Some(1), "only the other");
    h.app.browser.hold_background(false);
}

/// Two measured tracks wait for their sound vectors when one vector comes
/// with a sync: it is used at once, and its track waits no more.
#[test]
fn a_sound_vector_that_arrives_is_used_and_not_worked_out_again() {
    use fades_library::sound::{LEN, MODEL};
    let mut h = Harness::new("jobs-vector");
    h.app.browser.hold_background(true);
    let model = h.dir.join("model.onnx");
    std::fs::write(&model, b"stands in for the model").unwrap();
    let shared = h.app.browser.sound_model();
    shared.lock().unwrap().set_path(Some(model));
    let ids = h.tracks(&["A", "B"]);
    for &id in &ids {
        let lib = h.app.browser.library().unwrap();
        lib.save_measures(id, crate::matching::SIGNAL, &[("loudness", 0.5)])
            .unwrap();
    }
    h.app.browser.refresh();
    h.frame();
    h.frame();
    let waiting = |h: &Harness| {
        let jobs = h.app.browser.background_jobs();
        let job = jobs.iter().find(|j| j.kind == JobKind::Measures);
        job.and_then(|j| j.total)
    };
    assert_eq!(waiting(&h), Some(2), "both lack their vector");
    for (&id, left) in ids.iter().zip([Some(1), None]) {
        let lib = h.app.browser.library().unwrap();
        lib.save_sound(id, MODEL, &[0.5; LEN]).unwrap();
        h.app.browser.refresh();
        h.frame();
        h.frame();
        assert_eq!(waiting(&h), left);
    }
    h.app.browser.hold_background(false);
}

#[test]
fn the_bars_show_in_the_status_row_whatever_page_is_open() {
    let mut h = themed("jobs-pages");
    let ids = ready(&mut h, &["A", "B"]);
    h.app.browser.hold_background(true);
    h.app.browser.reanalyse_replaced(&ids);
    h.app.browser.look_for_sections(&ids);
    h.frame();
    let shows = |h: &mut Harness, page: &str| {
        let texts = frame_with_texts(h);
        for wanted in ["Analysing 0/2", "Detecting sections 0/2"] {
            assert!(
                texts.iter().any(|(t, _)| t.starts_with(wanted)),
                "{wanted} on the {page} page: {texts:?}"
            );
        }
    };
    shows(&mut h, "track list");
    h.app.browser.open_tagging_page();
    h.frame();
    shows(&mut h, "Tagging");
    h.app.browser.open_dupes_page();
    h.frame();
    shows(&mut h, "Duplicates");
    h.app.browser.open_sets_page();
    h.frame();
    shows(&mut h, "Sets");
    h.app.browser.open_editor_page();
    h.frame();
    shows(&mut h, "Track Editor");
    h.app.browser.hold_background(false);
}

#[test]
fn analyse_harder_shows_a_bar_while_it_waits_for_stems() {
    if !fades_separate::supported() {
        return;
    }
    let mut h = Harness::new("jobs-harder");
    super::stand_in_stems(&mut h);
    let ids = ready(&mut h, &["Harder"]);
    h.app.browser.hold_background(true);
    h.app.browser.analyse_harder(&ids);
    h.frame();
    let jobs = h.app.browser.background_jobs();
    let waiting = jobs
        .iter()
        .find(|j| j.kind == JobKind::HarderWaiting)
        .expect("a bar while it waits for stems");
    assert_eq!(waiting.label, "Analysing harder");
    assert!(
        waiting
            .current
            .as_deref()
            .is_some_and(|c| c.starts_with("waiting for stems")),
        "{waiting:?}"
    );
    assert!(
        kinds(&h).contains(&JobKind::Stems),
        "the separation waits too"
    );
    h.app.browser.hold_background(false);
    h.until("separated, then analysed harder", |app| {
        let left: Vec<JobKind> = app
            .browser
            .background_jobs()
            .iter()
            .map(|j| j.kind)
            .collect();
        ![JobKind::HarderWaiting, JobKind::Stems, JobKind::BeatGrids]
            .iter()
            .any(|k| left.contains(k))
    });
}

/// Track `id` loaded on deck A and playing, its own analysis on load over.
fn playing(h: &mut Harness, id: i64) {
    h.app.load_from_library(0, id);
    h.until("deck A loads", |app| {
        app.decks[0].track_id() == Some(id) && !app.decks[0].is_busy()
    });
    h.until_engine("the engine has it", |s| s.decks[0].loaded);
    h.until("its analysis on load is over", |app| {
        !app.decks[0].is_analysing()
    });
    h.press(fades_control::Action::PlayPause { deck: 0 });
    h.until_engine("it plays", |s| s.decks[0].playing);
}

/// A key's text unlike `shown`, with the analysis key it comes from.
fn another_key(shown: Option<&str>) -> (fades_analysis::key::Key, String) {
    (0..12)
        .map(|tonic| fades_analysis::key::Key { tonic, minor: true })
        .find_map(|key| {
            let text = MusicalKey::from_value(key.nml_value())?.open_key();
            (Some(text.as_str()) != shown).then_some((key, text))
        })
        .unwrap()
}

/// Frames until deck A shows `key`; the deck plays on and moves forward the
/// whole time (a reload would stop it or send it back).
fn until_shown(h: &mut Harness, key: &str, what: &str) {
    let mut at = h.app.engine_state().decks[0].position_s;
    let start = std::time::Instant::now();
    while h.app.decks[0].key_text() != Some(key) {
        assert!(start.elapsed() < super::WAIT, "timed out: {what}");
        h.frame();
        super::pause();
        let deck = h.app.engine_state().decks[0];
        assert!(deck.playing && deck.loaded, "{what}: it plays on");
        assert!(deck.position_s >= at, "{what}: never sent back");
        at = deck.position_s;
    }
    for _ in 0..10 {
        h.frame();
    }
    let deck = h.app.engine_state().decks[0];
    assert!(deck.playing && deck.position_s >= at, "{what}: it plays on");
}

#[test]
fn a_new_analysis_gives_the_playing_deck_its_key_and_loudness() {
    let mut h = Harness::new("jobs-facts-analysis");
    let id = long_track(&mut h, "Facts");
    playing(&mut h, id);
    let generation = h.app.decks[0].track_id();
    let (key, text) = another_key(h.app.decks[0].key_text());
    h.app.browser.deliver_analysis(crate::analysis_queue::Done {
        track: id,
        parts: crate::analysis_queue::Parts {
            bpm: false,
            grid: false,
            ..crate::analysis_queue::Parts::default()
        },
        result: Ok(fades_analysis::Analysis {
            beatgrid: None,
            tempo_map: None,
            key: Some(key),
            loudness: Some(fades_analysis::loudness::Loudness {
                integrated_lufs: -7.25,
                peak_db: -0.5,
                true_peak_db: -0.4,
            }),
        }),
        overview: Vec::new(),
        sound: None,
        measures: Vec::new(),
        automatic: None,
    });
    until_shown(&mut h, &text, "the analysis");
    assert_eq!(h.app.decks[0].lufs(), Some(-7.25), "the new loudness");
    assert_eq!(h.app.decks[0].track_id(), generation, "the same track");
    assert!(!h.app.decks[0].is_busy(), "not loading again");
}

#[test]
fn a_rescan_that_changes_the_key_reaches_the_playing_deck() {
    let mut h = Harness::new("jobs-facts-rescan");
    let id = long_track(&mut h, "Rescan");
    playing(&mut h, id);
    let (key, text) = another_key(h.app.decks[0].key_text());
    let scan = fades_library::scan::FileScan {
        tags: fades_library::tags::FileTags {
            title: "Rescan".into(),
            key_text: text.clone(),
            musical_key: Some(key.nml_value()),
            ..fades_library::tags::FileTags::default()
        },
        size_kib: None,
        mtime: None,
    };
    h.app
        .browser
        .deliver_rescan(id, crate::rescan_queue::Outcome::Read(Box::new(scan)));
    until_shown(&mut h, &text, "the rescan");
    assert!(!h.app.decks[0].is_busy(), "not loading again");
}
