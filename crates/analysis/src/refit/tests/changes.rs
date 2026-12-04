//! Tempo changes found over whole synthetic tracks.

use fades_formats::tempo::TempoMap;

use super::super::signals::{
    Fixture, breaking, constant, drummer, off_beat_hats, ramping, stepping,
};
use super::super::{Verdict, detect, tempo_changes};
use super::{all, worst_miss};
use crate::tempo::{BpmRange, estimate};

fn found(fixture: &Fixture) -> Option<TempoMap> {
    let grid = estimate(&fixture.env, BpmRange::AUTOMATIC).expect("a grid");
    tempo_changes(&fixture.env, &grid)
}

#[test]
fn loud_off_beat_hats_never_move_the_grid_between_the_beats() {
    let f = off_beat_hats();
    let grid = estimate(&f.env, BpmRange::AUTOMATIC).expect("a grid");
    let found = detect(&f.env, &grid);
    eprintln!(
        "off-beat hats: estimate {:.2} BPM, {:?}, phase {:.2} beat, worst miss {:.1} ms",
        grid.bpm,
        found.verdict,
        found.phase,
        found.worst_miss_s * 1e3
    );
    if let Some(map) = &found.map {
        let quarter = 0.25 * 60.0 / 128.0;
        assert!(
            worst_miss(map, &f.clicks, all(&f.clicks)) < quarter,
            "on the beats"
        );
    } else {
        assert_ne!(found.verdict, Verdict::Changes);
    }
}

#[test]
fn the_guards_pass_real_changes() {
    for (name, fixture) in [("step", stepping()), ("ramp", ramping())] {
        let grid = estimate(&fixture.env, BpmRange::AUTOMATIC).expect("a grid");
        let found = detect(&fixture.env, &grid);
        eprintln!(
            "{name}: {:?}, phase {:.3} beat, main {:?} vs {:.2} BPM",
            found.verdict, found.phase, found.main_bpm, grid.bpm
        );
        assert_eq!(found.verdict, Verdict::Changes, "{name}");
    }
}

#[test]
fn steady_tracks_keep_their_grid() {
    for (name, fixture) in [
        ("constant", constant()),
        ("drummer", drummer()),
        ("breakdown", breaking()),
    ] {
        assert_eq!(found(fixture), None, "{name}");
    }
}

#[test]
fn a_tempo_step_is_found() {
    let f = stepping();
    let map = found(f).expect("a tempo map");
    let miss = worst_miss(&map, &f.clicks, all(&f.clicks));
    eprintln!(
        "step found: worst miss {:.2} ms, {} pins",
        miss * 1e3,
        map.anchors().len()
    );
    assert!(miss < 0.003, "{miss}");
    assert!(map.anchors().len() <= 6, "{:?}", map.anchors());
    assert!((map.local_bpm(f.clicks.lines[60]) - 124.0).abs() < 0.05);
    assert!((map.local_bpm(f.clicks.lines[200]) - 128.0).abs() < 0.05);
}

#[test]
fn a_tempo_ramp_is_found() {
    let f = ramping();
    let map = found(f).expect("a tempo map");
    let miss = worst_miss(&map, &f.clicks, all(&f.clicks));
    eprintln!(
        "ramp found: worst miss {:.2} ms, {} pins",
        miss * 1e3,
        map.anchors().len()
    );
    assert!(miss < 0.004, "{miss}");
    assert!((map.local_bpm(f.clicks.lines[2]) - 120.0).abs() < 0.3);
    assert!((map.local_bpm(f.clicks.lines[250]) - 126.0).abs() < 0.3);
}
