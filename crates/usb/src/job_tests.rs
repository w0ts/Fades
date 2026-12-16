use super::*;
use crate::export::Options;
use crate::pdb::seed;

fn same(s: &str) -> String {
    s.to_owned()
}

#[test]
fn estimates_read_as_rough_times() {
    let eta = |s| format_eta(s, &same);
    assert_eq!(eta(None), "");
    assert_eq!(eta(Some(0.0)), "almost done");
    assert_eq!(eta(Some(30.0)), "under a minute left");
    assert_eq!(eta(Some(150.0)), "about 2 min left");
    assert_eq!(eta(Some(3600.0)), "about 1 h left");
    assert_eq!(eta(Some(3900.0)), "about 1 h 05 left");
    assert!((1..=8).contains(&worker_count(100)));
    assert_eq!(worker_count(0), 1);
}

/// What the app's Next ranks the track on.
fn analysed() -> fades_library::drive_analysis::TrackAnalysis {
    fades_library::drive_analysis::TrackAnalysis {
        bpm: Some(128.0),
        ..fades_library::drive_analysis::TrackAnalysis::default()
    }
}

#[test]
fn a_run_analyses_caches_and_reports() {
    let music = tempfile::tempdir().expect("music");
    let key = tempfile::tempdir().expect("key");
    let cache_dir = tempfile::tempdir().expect("cache");
    let source = music.path().join("not audio.mp3");
    std::fs::write(&source, b"not audio").expect("write");
    let job = |cache: WaveformCache| Job {
        tracks: vec![DeviceTrack {
            source: source.clone(),
            title: "T".into(),
            ..DeviceTrack::default()
        }],
        dest: key.path().to_path_buf(),
        seed: seed::build(),
        playlists: Vec::new(),
        options: Options {
            merge: false,
            refresh_existing: true,
            reanalyse: false,
            today: "2026-12-03".into(),
        },
        sweep_orphans: true,
        cache: Some(cache),
        offset_ms: 0.0,
        pace: None,
        drive_analysis: [(source.clone(), analysed())].into_iter().collect(),
        engine: true,
    };
    let status = Mutex::new(Status::default());
    let stop = AtomicBool::new(false);
    let out = run(job(WaveformCache::new(cache_dir.path())), &status, &stop);
    let report = out.report.expect("report");
    assert!(report.ok(), "{:?}", report.errors);
    assert_eq!(report.on_key, 1);
    assert_eq!(out.nml_written, 1, "the collection; no playlists named");
    assert!(key.path().join("Traktor/collection.nml").is_file());
    assert_eq!(out.no_waveform, vec!["not audio.mp3".to_owned()]);
    assert_eq!(out.drive_analysis, 1, "the key's analysis file for Fades");
    assert_eq!(
        out.engine.as_ref().map(|c| c.added),
        Some(1),
        "the Engine library"
    );
    assert!(crate::engine::db_path(key.path()).is_file());
    let for_fades = fades_library::drive_analysis::read_trusted(key.path())
        .expect("read")
        .expect("written");
    assert_eq!(for_fades.entries[0].analysis.bpm, Some(128.0));
    assert!(for_fades.entries[0].path.starts_with("Contents/"));
    let last = status.lock().expect("status").clone();
    assert_eq!(
        (last.step, last.what.as_str()),
        (Step::Finishing, "Finishing…")
    );
    assert_eq!(last.bar(), (4, 4), "a finished run fills the bar");
    stop.store(true, Ordering::Relaxed);
    let stopped = run(job(WaveformCache::new(cache_dir.path())), &status, &stop);
    assert!(stopped.stopped && stopped.report.is_none());
}

#[test]
fn the_bar_moves_forward_through_the_steps() {
    let at = |step, count| {
        Status {
            step,
            count,
            tracks: 10,
            ..Status::default()
        }
        .bar()
    };
    let walk = [
        at(Step::Analysing, None),
        at(Step::Analysing, Some((4, 10))),
        at(Step::Analysing, Some((10, 10))),
        at(Step::Copying, Some((1, 2))),
        at(Step::Copying, Some((2, 2))),
        at(Step::Writing, Some((3, 3))),
        at(Step::Database, None),
        at(Step::Recording, Some((1, 4))),
        at(Step::Recording, Some((4, 4))),
        at(Step::Finishing, None),
    ];
    assert!(walk.iter().all(|&(_, total)| total == 40));
    let done: Vec<usize> = walk.iter().map(|&(d, _)| d).collect();
    assert_eq!(done, [0, 4, 10, 15, 20, 30, 30, 32, 40, 40]);
    assert_eq!(
        at(Step::Copying, Some((9, 0))),
        (10, 40),
        "nothing to count"
    );
    assert_eq!(Status::default().bar(), (0, 4), "before the first word");
}

#[test]
fn the_line_says_the_step_the_count_the_track_and_the_time_left() {
    let copying = Status {
        step: Step::Copying,
        count: Some((12, 300)),
        name: "Song.mp3".into(),
        seconds_left: Some(150.0),
        tracks: 300,
        ..Status::default()
    };
    assert_eq!(
        copying.line(&same),
        "Copying 12 of 300 tracks — Song.mp3   ·   about 2 min left"
    );
    let early = Status {
        seconds_left: None,
        name: String::new(),
        ..copying
    };
    assert_eq!(early.line(&same), "Copying 12 of 300 tracks");
    let database = Status {
        step: Step::Database,
        what: "Writing the database…".into(),
        ..Status::default()
    };
    assert_eq!(database.line(&same), "Writing the database…");
    let other = |s: &str| match s {
        "Copying" => "Kopie".to_owned(),
        "{step} {done} of {of} tracks" => "{step}: {done}/{of}".to_owned(),
        _ => s.to_owned(),
    };
    assert_eq!(
        early.line(&other),
        "Kopie: 12/300",
        "every word goes through the translation"
    );
}

#[test]
fn decoding_takes_a_turn_of_the_pace_per_track() {
    use std::sync::atomic::AtomicUsize;
    let turns = std::sync::Arc::new(AtomicUsize::new(0));
    let counted = turns.clone();
    let pace = crate::job::Pace(std::sync::Arc::new(move || {
        counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::new(())
    }));
    let paths = vec![
        std::path::PathBuf::from("/no/such/a.mp3"),
        std::path::PathBuf::from("/no/such/b.mp3"),
    ];
    let stop = std::sync::atomic::AtomicBool::new(false);
    let mut seen = 0;
    crate::job::analyse_many(&paths, &stop, Some(&pace), &mut |_, _| seen += 1);
    assert_eq!(seen, 2);
    assert_eq!(turns.load(std::sync::atomic::Ordering::Relaxed), 2);
}
