use std::path::Path;

use fades_formats::tempo::{Anchor, TempoMap};

use super::*;
use crate::AnalysisUpdate;

fn cue(kind: i32, start_s: f64, hotcue: Option<u8>) -> CuePoint {
    CuePoint {
        kind,
        name: String::new(),
        start_s,
        len_s: 0.0,
        hotcue,
        display_order: 0,
        repeats: -1,
        color: None,
    }
}

/// A library with one analysed track (124 BPM from 0.25 s, 300 s long)
/// holding a cue, a grid marker on a pad and one off the pads.
fn with_marked_track() -> (Library, i64) {
    let mut lib = Library::open_in_memory().unwrap();
    let id = lib.add_file(Path::new("/m/Ann - A.mp3")).unwrap();
    lib.save_analysis(
        id,
        &AnalysisUpdate {
            bpm: Some(124.0),
            grid_anchor_s: Some(0.25),
            duration_s: Some(300.0),
            ..AnalysisUpdate::default()
        },
    )
    .unwrap();
    lib.save_cues(
        id,
        &[
            cue(CuePoint::CUE, 10.0, Some(0)),
            cue(CuePoint::GRID, 62.2, Some(1)),
        ],
    )
    .unwrap();
    lib.conn
        .execute(
            "INSERT INTO cues (track_id, position, kind, start_s) VALUES (?1, 9, 4, 120.0)",
            [id],
        )
        .unwrap();
    (lib, id)
}

fn kinds(lib: &Library, id: i64) -> Vec<i32> {
    lib.cues(id).unwrap().iter().map(|c| c.kind).collect()
}

#[test]
fn a_track_without_a_map_plays_its_old_grid() {
    let (lib, id) = with_marked_track();
    let track = lib.track(id).unwrap().unwrap();
    assert_eq!(track.grid_map, None);
    let cues = lib.cues(id).unwrap();
    assert_eq!(legacy_markers(&cues), [62.2], "the pad marker only");
    let map = track_map(&track, &cues).unwrap();
    assert_eq!(map, TempoMap::from_legacy(124.0, 0.25, &[62.2]).unwrap());
    assert_eq!(lib.tempo_map(id).unwrap(), Some(map));
    let plain = TrackRow {
        bpm: Some(0.0),
        grid_anchor_s: Some(0.0),
        ..TrackRow::default()
    };
    assert_eq!(track_map(&plain, &[]), None, "no tempo, no grid");
}

#[test]
fn the_first_saved_map_takes_the_markers_in() {
    let (mut lib, id) = with_marked_track();
    let map = lib
        .tempo_map(id)
        .unwrap()
        .unwrap()
        .with_marker_at(150.0)
        .unwrap();
    assert!(lib.save_grid_map(id, &map).unwrap());
    let track = lib.track(id).unwrap().unwrap();
    assert_eq!(track.grid_map.as_ref(), Some(&map));
    assert_eq!(kinds(&lib, id), [CuePoint::CUE], "the marker cues went");
    assert_eq!(track.grid_anchor_s, Some(0.25), "the first bar");
    assert_eq!(track.bpm, Some(map.main_bpm(300.0)));
    // The cues no longer count: the map is the grid.
    assert_eq!(
        track_map(&track, &[cue(CuePoint::GRID, 5.0, Some(3))]),
        Some(map)
    );
}

#[test]
fn a_constant_map_stores_the_same_tempo_and_anchor() {
    let mut lib = Library::open_in_memory().unwrap();
    let id = lib.add_file(Path::new("/m/B.mp3")).unwrap();
    let map = TempoMap::constant(127.993, 0.012_345).unwrap();
    lib.save_grid_map(id, &map).unwrap();
    let t = lib.track(id).unwrap().unwrap();
    assert_eq!((t.bpm, t.grid_anchor_s), (Some(127.993), Some(0.012_345)));
    assert_eq!(bpm_text(&t), "127.99");
}

#[test]
fn a_locked_track_keeps_its_grid() {
    let (mut lib, id) = with_marked_track();
    lib.set_locked(&[id], true).unwrap();
    let map = TempoMap::constant(100.0, 1.0).unwrap();
    assert!(!lib.save_grid_map(id, &map).unwrap());
    let t = lib.track(id).unwrap().unwrap();
    assert_eq!((t.bpm, t.grid_map), (Some(124.0), None));
    assert_eq!(kinds(&lib, id).len(), 4);
}

#[test]
fn an_unreadable_map_falls_back_to_the_old_fields() {
    let (lib, id) = with_marked_track();
    lib.conn
        .execute(
            "UPDATE tracks SET grid_map = '{\"v\":1}' WHERE id = ?1",
            [id],
        )
        .unwrap();
    let track = lib.track(id).unwrap().unwrap();
    assert_eq!(track.grid_map, None);
    assert_eq!(
        lib.tempo_map(id).unwrap(),
        TempoMap::from_legacy(124.0, 0.25, &[62.2])
    );
}

#[test]
fn an_analysis_retimes_a_stored_map_and_keeps_its_markers() {
    let (mut lib, id) = with_marked_track();
    let map = lib.tempo_map(id).unwrap().unwrap();
    lib.save_grid_map(id, &map).unwrap();
    let update = |bpm, grid_anchor_s| AnalysisUpdate {
        bpm: Some(bpm),
        grid_anchor_s,
        ..AnalysisUpdate::default()
    };
    lib.save_analysis(id, &update(125.0, Some(0.1))).unwrap();
    let t = lib.track(id).unwrap().unwrap();
    let expected = TempoMap::from_legacy(125.0, 0.1, &[62.2]).unwrap();
    assert_eq!(t.grid_map.as_ref(), Some(&expected));
    assert_eq!(t.grid_anchor_s, Some(0.1));
    assert_eq!(kinds(&lib, id), [CuePoint::CUE], "no grid cue comes back");
    // A tempo alone keeps the first pin.
    lib.save_analysis(id, &update(124.5, None)).unwrap();
    let t = lib.track(id).unwrap().unwrap();
    assert_eq!(
        t.grid_map,
        TempoMap::from_legacy(124.5, 0.1, &[62.2]),
        "the anchor stays"
    );
}

#[test]
fn the_browser_marks_a_changing_tempo() {
    let pin = |time_s, beat| Anchor { time_s, beat };
    let map = TempoMap::new(vec![pin(0.0, 0), pin(8.0, 16), pin(15.5, 32)], 120.0).unwrap();
    let track = TrackRow {
        bpm: Some(map.main_bpm(200.0)),
        duration_s: Some(200.0),
        grid_map: Some(map.clone()),
        ..TrackRow::default()
    };
    assert_eq!(bpm_text(&track), "128.00 ~");
    let steady = TrackRow {
        grid_map: TempoMap::from_legacy(124.0, 0.1, &[31.06]),
        ..track.clone()
    };
    assert_eq!(bpm_text(&steady), "128.00");
    assert_eq!(bpm_text(&TrackRow::default()), "");
}

#[test]
fn the_library_file_carries_the_map_and_older_files_read() {
    let (mut lib, id) = with_marked_track();
    let map = lib.tempo_map(id).unwrap().unwrap();
    lib.save_grid_map(id, &map).unwrap();
    let text = lib.export_collection().unwrap();
    assert!(text.contains("grid_map"));
    let file = std::env::temp_dir().join(format!("fades-grid-{}.fades", std::process::id()));
    std::fs::write(&file, &text).unwrap();
    let mut other = Library::open_in_memory().unwrap();
    other.import_file(&file, None).unwrap();
    let back = other.track_by_path("/m/Ann - A.mp3").unwrap().unwrap();
    assert_eq!(back.grid_map, Some(map));
    // A file of an earlier version has no map: the old fields stand.
    let mut older: serde_json::Value = serde_json::from_str(&text).unwrap();
    for track in older["tracks"].as_array_mut().unwrap() {
        track["fields"].as_object_mut().unwrap().remove("grid_map");
    }
    std::fs::write(&file, older.to_string()).unwrap();
    let mut third = Library::open_in_memory().unwrap();
    third.import_file(&file, None).unwrap();
    let _ = std::fs::remove_file(&file);
    let old = third.track_by_path("/m/Ann - A.mp3").unwrap().unwrap();
    assert_eq!((old.grid_map, old.bpm), (None, back.bpm));
}
