//! The grid fitted through helpers, on synthetic click tracks.

use fades_formats::tempo::{Beats, TempoMap};

use super::super::signals::{Fixture, breaking, constant, drummer, ramping, stepping};
use super::super::{Helper, HelperKind, Mode, SNAP_S, refit, snap};
use super::{all, worst_miss};
use crate::onset::Envelopes;
use crate::tempo::GRID_LEAD_S;
use crate::tempo::novelty;

/// A helper at beat `k`'s line, placed by a click `off_s` away and snapped.
fn helper(fixture: &Fixture, k: usize, kind: HelperKind, off_s: f64) -> Helper {
    let line = fixture.clicks.lines[k];
    let time_s = snap(&novelty(&fixture.env), line + off_s).expect("an onset near the click");
    Helper { time_s, kind }
}

fn bar(fixture: &Fixture, k: usize) -> Helper {
    helper(fixture, k, HelperKind::Bar(k as i64 / 4 + 1), 0.012)
}

#[test]
fn a_click_snaps_to_the_nearest_onset_within_reach() {
    let f = constant();
    let n = novelty(&f.env);
    let line = f.clicks.lines[40];
    for off in [-0.02, 0.0, 0.015, SNAP_S - 0.002] {
        let snapped = snap(&n, line + off).expect("snaps");
        assert!((snapped - line).abs() < 0.001, "{off}: {snapped} vs {line}");
    }
    assert_eq!(snap(&n, line + 0.1), None, "between the kicks");
    assert_eq!(snap(&[], 1.0), None);
}

#[test]
fn snapping_passes_over_weak_peaks() {
    // A strong onset at frame 1000, a weak one just after it, and a faint
    // one alone at frame 1700.
    let mut n = vec![0.0f32; 2000];
    n[999..=1001].copy_from_slice(&[5.0, 10.0, 5.0]);
    n[1004] = 2.0;
    n[1700] = 0.5;
    let line = |i: f64| Envelopes::time_of(i) - GRID_LEAD_S;
    let snapped = snap(&n, line(1004.0)).expect("the strong onset");
    assert!((snapped - line(1000.0)).abs() < 1e-9, "{snapped}");
    assert_eq!(
        snap(&n, line(1700.0)),
        None,
        "under a tenth of the strongest"
    );
    assert_eq!(snap(&n, line(1300.0)), None, "nothing within reach");
}

#[test]
fn steady_between_bar_helpers_recovers_a_tempo_step() {
    let f = stepping();
    let current = TempoMap::constant(124.0, f.clicks.lines[0]).unwrap();
    let helpers = [bar(f, 0), bar(f, 128), bar(f, 252)];
    let map = refit(&novelty(&f.env), &current, &helpers, Mode::Steady);
    let miss = worst_miss(&map, &f.clicks, all(&f.clicks));
    eprintln!(
        "step, steady through 3 bar helpers: worst miss {:.2} ms",
        miss * 1e3
    );
    assert!(miss < 0.003, "{miss}");
    assert_eq!(map.beat_at(f.clicks.lines[128]).round(), 128.0, "bar 33");
    assert!((map.local_bpm(f.clicks.lines[60]) - 124.0).abs() < 0.05);
    assert!((map.local_bpm(f.clicks.lines[200]) - 128.0).abs() < 0.05);
}

#[test]
fn follow_between_bar_helpers_recovers_a_tempo_ramp() {
    let f = ramping();
    let current = TempoMap::constant(121.6, f.clicks.lines[0]).unwrap();
    let helpers = [bar(f, 0), bar(f, 252)];
    let map = refit(&novelty(&f.env), &current, &helpers, Mode::Follow);
    let miss = worst_miss(&map, &f.clicks, all(&f.clicks));
    eprintln!(
        "ramp, follow through 2 bar helpers: worst miss {:.2} ms, {} pins",
        miss * 1e3,
        map.anchors().len()
    );
    assert!(miss < 0.003, "{miss}");
    assert!((map.local_bpm(f.clicks.lines[2]) - 120.0).abs() < 0.3);
    assert!((map.local_bpm(f.clicks.lines[250]) - 126.0).abs() < 0.3);
}

#[test]
fn the_count_between_beat_helpers_is_tried_one_off() {
    let f = constant();
    // The current grid counts 63 beats where 64 are played.
    let current = TempoMap::constant(126.0, f.clicks.lines[0]).unwrap();
    let helpers = [
        helper(f, 10, HelperKind::Beat, -0.01),
        helper(f, 74, HelperKind::Beat, 0.01),
    ];
    let map = refit(&novelty(&f.env), &current, &helpers, Mode::Steady);
    let between = map.beat_at(f.clicks.lines[74]) - map.beat_at(f.clicks.lines[10]);
    assert!((between - 64.0).abs() < 0.01, "{between}");
    let miss = worst_miss(&map, &f.clicks, 10..75);
    eprintln!("count one off, steady: worst miss {:.2} ms", miss * 1e3);
    assert!(miss < 0.003, "{miss}");
}

#[test]
fn a_loose_drummer_is_followed_smoothly() {
    let f = drummer();
    let current = TempoMap::constant(128.0, f.clicks.lines[0]).unwrap();
    let map = refit(&novelty(&f.env), &current, &[], Mode::Follow);
    let miss = worst_miss(&map, &f.clicks, all(&f.clicks));
    eprintln!(
        "drummer ±8 ms, follow without helpers: worst miss of the steady beat {:.2} ms, {} pins",
        miss * 1e3,
        map.anchors().len()
    );
    assert!(miss < 0.005, "{miss}");
}

#[test]
fn without_helpers_the_whole_track_is_fitted() {
    let f = constant();
    let off = TempoMap::constant(127.9, f.clicks.lines[0] + 0.01).unwrap();
    let steady = refit(&novelty(&f.env), &off, &[], Mode::Steady);
    assert!(steady.is_constant());
    let miss = worst_miss(&steady, &f.clicks, all(&f.clicks));
    eprintln!("no helpers, steady: worst miss {:.2} ms", miss * 1e3);
    assert!(miss < 0.003, "{miss}");
    assert_eq!(
        steady.beat_at(f.clicks.lines[8]).round(),
        8.0,
        "bar phase kept"
    );

    let r = ramping();
    let current = TempoMap::constant(121.6, r.clicks.lines[0]).unwrap();
    let follow = refit(&novelty(&r.env), &current, &[], Mode::Follow);
    let miss = worst_miss(&follow, &r.clicks, all(&r.clicks));
    eprintln!("no helpers, ramp followed: worst miss {:.2} ms", miss * 1e3);
    assert!(miss < 0.003, "{miss}");
}

#[test]
fn one_helper_moves_the_grid_onto_it_at_the_tempo_played() {
    let f = constant();
    let current = TempoMap::constant(127.8, f.clicks.lines[0] + 0.02).unwrap();
    let helpers = [helper(f, 100, HelperKind::Beat, 0.0)];
    let map = refit(&novelty(&f.env), &current, &helpers, Mode::Steady);
    assert!(map.is_constant());
    let miss = worst_miss(&map, &f.clicks, all(&f.clicks));
    eprintln!("one helper, steady: worst miss {:.2} ms", miss * 1e3);
    assert!(miss < 0.003, "{miss}");
}

#[test]
fn helpers_set_the_beat_numbers() {
    let f = constant();
    let n = novelty(&f.env);
    // The current grid starts its bars one beat late.
    let current = TempoMap::constant(128.0, f.clicks.lines[1]).unwrap();
    let on = |kind| {
        [
            helper(f, 9, kind, 0.0),
            helper(f, 41, HelperKind::Beat, 0.0),
        ]
    };
    let beat_at = |map: &TempoMap| map.beat_at(f.clicks.lines[9]).round();
    let kept = refit(&n, &current, &on(HelperKind::Beat), Mode::Steady);
    assert_eq!(beat_at(&kept), current.beat_at(f.clicks.lines[9]).round());
    let downbeat = refit(&n, &current, &on(HelperKind::Downbeat), Mode::Steady);
    assert_eq!(beat_at(&downbeat).rem_euclid(4.0), 0.0);
    let bar = refit(&n, &current, &on(HelperKind::Bar(5)), Mode::Follow);
    assert_eq!(beat_at(&bar), 16.0);
}

#[test]
fn bar_helpers_carry_the_grid_through_a_breakdown() {
    let f = breaking();
    let current = TempoMap::constant(125.5, f.clicks.lines[0]).unwrap();
    let helpers = [bar(f, 0), bar(f, 124), bar(f, 196), bar(f, 252)];
    for mode in [Mode::Steady, Mode::Follow] {
        let map = refit(&novelty(&f.env), &current, &helpers, mode);
        let miss = worst_miss(&map, &f.clicks, all(&f.clicks));
        eprintln!("breakdown, {mode:?}: worst miss {:.2} ms", miss * 1e3);
        assert!(miss < 0.003, "{mode:?}: {miss}");
    }
}

#[test]
fn nothing_to_track_keeps_the_grid() {
    let current = TempoMap::constant(128.0, 0.1).unwrap();
    let helpers = [Helper {
        time_s: 1.0,
        kind: HelperKind::Beat,
    }];
    assert_eq!(
        refit(&[0.0; 500], &current, &helpers, Mode::Steady),
        current
    );
}
